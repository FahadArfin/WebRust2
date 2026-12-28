"""Run local MSE cases in a real WebRust2 host and collect browser POSTs."""

import argparse
import json
import math
import os
from pathlib import Path
from queue import Empty, Queue
from tempfile import TemporaryDirectory, TemporaryFile
from time import monotonic
from unittest.mock import patch

from fixtures import WEBM_CODECS, generate
from host_process import launch
from telemetry import serve

HERE = Path(__file__).resolve().parent
SUITES = {
    "smoke": ["muxed", "lifecycle"],
    "all": ["muxed", "lifecycle", "negative", "multi"],
}
BACK_BUFFER_WINDOWS = {"back-buffer": 6, "back-buffer-control": 0}
APPEND_MEMORY_MIB = 1
PLAYBACK = {"muxed", "multi", "append-memory", *WEBM_CODECS, *BACK_BUFFER_WINDOWS}


def test_page(cases, files):
    # Separate script tags allow the bootstrap to report case syntax errors.
    sources = ["harness", "playback", "lifecycle", "negative"]
    if BACK_BUFFER_WINDOWS.keys() & set(cases):
        sources.append("back_buffer")
    if "append-memory" in cases:
        sources.append("append_memory")
    scripts = "".join(
        "<script>\n" + (HERE / f"{name}.js").read_text(encoding="utf-8") + "\n</script>"
        for name in sources
    )
    return (
        "<!doctype html><meta charset=utf-8><title>WebRust2 MSE</title><body>"
        + scripts
        + f"<script>runSuite({json.dumps(cases)}, {json.dumps(files)});</script>"
    )


def verdict(report):
    cases, events = report["cases"], report["events"]
    if not events or events[0] != {"type": "boot", "cases": cases}:
        return "invalid-telemetry"
    results = [event for event in events if event.get("type") == "result"]
    if [result.get("name") for result in results] != cases:
        return "incomplete"
    failures = []
    for result in results:
        if result.get("status") != "pass":
            category = result.get("category")
            if category not in ("unsupported", "script-error", "timeout", "media", "dom",
                                "assertion", "fixture"):
                category = "failed"
            failures.append(category)
            continue
        sample = result.get("evidence")
        if not isinstance(sample, dict) or not result.get("updates"):
            return "missing-evidence"
        if result["name"] == "append-memory" and sample.get("rejectedBytes") != (
            APPEND_MEMORY_MIB * 1024 * 1024 + 1
        ):
            return "missing-evidence"
        if result["name"] in PLAYBACK:
            if not (
                sample.get("mediaDelta", 0) >= 0.18
                and sample.get("elapsedMs", 0) >= 250
                and sample.get("videoWidth", 0) > 0
                and sample.get("videoHeight", 0) > 0
                and sample.get("buffered")
            ):
                return "missing-playback"
            pixels = sample.get("canvas", {})
            if pixels.get("changedPixels", 0) >= 3 and pixels.get("coloredPixels", 0) >= 10:
                result["videoEvidence"] = "moving-pixels"
            elif (sample.get("frameCallbacks") or 0) >= 2:
                result["videoEvidence"] = "frame-callbacks"
            else:
                result["videoEvidence"] = "media-clock-only"
                if report["requireFrames"]:
                    result.update(status="fail", category="missing-frames")
                    failures.append("missing-frames")
    if failures:
        return failures[0] if len(set(failures)) == 1 else "failed"
    return "pass"


def collect(process, queue, report, timeout):
    deadline = monotonic() + timeout
    events = report["events"]
    while (remaining := deadline - monotonic()) > 0:
        try:
            event = queue.get(timeout=min(0.1, remaining))
        except Empty:
            code = process.poll()
            if code is not None:
                report["exitCode"] = code
                return "host-exited"
            continue
        events.append(event)
        kind = event.get("type")
        if kind in ("script-error", "unsupported"):
            return kind
        if kind == "done":
            return verdict(report)
        if len(events) >= 256:
            return "excess-telemetry"
    return "timeout" if events else "no-telemetry"


def run(args, report):
    if not args.exe.is_file():
        raise FileNotFoundError(f"Host executable was not found: {args.exe}")
    back_window = BACK_BUFFER_WINDOWS.get(args.case)
    with TemporaryDirectory(prefix="webrust2-mse-") as tmp:
        directory = Path(tmp)
        cases = set(report["cases"])
        tracks = cases & {"muxed", *WEBM_CODECS}
        if cases & {"lifecycle", "negative", "multi", "append-memory", *BACK_BUFFER_WINDOWS}:
            tracks.add("video")
        if "multi" in cases:
            tracks.add("audio")
        files = generate(directory, args.ffmpeg, tracks=tracks,
                         seconds=14 if back_window is not None else 3.5)
        media = {path.name: path.read_bytes() for path in directory.iterdir()}
    report["fixtures"] = {
        key: {"mime": fixture["mime"], "fragments": len(fixture["segments"])}
        for key, fixture in files.items()
    }
    host_env = {}
    if back_window is not None:
        fixture_bytes = sum(map(len, media.values()))
        if len(files["video"]["segments"]) != 14 or not 0 < fixture_bytes < 1024 * 1024:
            raise ValueError("Expected 14 one-second fragments below the native byte quota")
        report.update(backBufferWindowSeconds=back_window, fixtureBytes=fixture_bytes)
        host_env["WEBRUST2_MSE_BACK_SECONDS"] = str(back_window)
    if args.case == "append-memory":
        limit = APPEND_MEMORY_MIB * 1024 * 1024
        if sum(map(len, media.values())) >= limit:
            raise ValueError("The playback fixture must fit the append memory limit")
        host_env["WEBRUST2_MSE_APPEND_MEMORY_MIB"] = str(APPEND_MEMORY_MIB)
        report["appendMemoryLimitBytes"] = limit
    queue = Queue(maxsize=256)
    page = test_page(report["cases"], files)
    with serve(page, media, queue) as url:
        with (args.host_log.open("xb") if args.host_log else TemporaryFile()) as log:
            with patch.dict(os.environ, host_env), launch(
                args.exe, url, log, args.isolated_desktop
            ) as process:
                return collect(process, queue, report, args.timeout)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", required=True, type=Path, help="WebRust2 MSE host executable")
    parser.add_argument("--ffmpeg", default="ffmpeg", help="FFmpeg executable")
    parser.add_argument("--isolated-desktop", action="store_true", help="Windows only")
    parser.add_argument("--case", choices=[*SUITES, *SUITES["all"], *WEBM_CODECS,
                                          *BACK_BUFFER_WINDOWS, "append-memory"], default="smoke")
    parser.add_argument("--timeout", type=float, help="Host timeout in seconds (8 or 25 for eviction)")
    parser.add_argument("--require-frames", action="store_true",
                        help="Require changing canvas pixels or multiple video frame callbacks")
    parser.add_argument("--json", type=Path, help="Also save the result to this file")
    parser.add_argument("--host-log", type=Path, help="New local file for host stdout/stderr")
    args = parser.parse_args()
    if args.timeout is None:
        args.timeout = 25 if args.case in BACK_BUFFER_WINDOWS else 8
    if not math.isfinite(args.timeout) or args.timeout <= 0:
        parser.error("--timeout must be finite and positive")
    start = monotonic()
    cases = SUITES.get(args.case, [args.case])
    if args.require_frames and not PLAYBACK.intersection(cases):
        parser.error("--require-frames needs a playback case")
    report = {"cases": cases, "events": [], "requireFrames": args.require_frames}
    try:
        report["status"] = run(args, report)
    except (OSError, RuntimeError, ValueError) as error:
        report.update(status="harness-error", message=str(error))
    report["elapsedSeconds"] = round(monotonic() - start, 3)
    output = json.dumps(report, indent=2)
    print(output)
    if args.json:
        args.json.write_text(output + "\n", encoding="utf-8")
    if report["status"] == "harness-error":
        return 2
    return 0 if report["status"] == "pass" else 1


if __name__ == "__main__":
    raise SystemExit(main())
