r"""Check native AV1 MSE presentation on an isolated Windows desktop.

From WebRust2, run:
  python mse/tests/av1.py --exe .\mse\target\release\webrust2-mse.exe
  python mse/tests/av1.py --exe .\mse\target\release\webrust2-mse.exe --ten-bit --webm
"""

import argparse
import json
import os
from pathlib import Path
from queue import Empty, Queue
from tempfile import TemporaryDirectory, TemporaryFile
from time import monotonic
from unittest.mock import patch

from fixtures import _boxes, _encode, _webm, _write_segments
from host_process import _launch_windows
from presentation import CENTER_COLORS, HEIGHT, RATE, WIDTH, frame, pixel_phase, probe_events, test_page
from telemetry import serve


SIZE = (WIDTH * 2, HEIGHT * 2)
HOST_TIMEOUT = 8
NATIVE_COUNTERS = ("d3d11Av1", "d3d11Convert", "d3d11Interop")
TRANSFER_ERRORS = (
    "surfaceReadbacks", "interopFallbacks", "failedTransfers", "failedRegistrations", "failedUnlocks",
)
FRAGMENT_FLAGS = "+empty_moov+delay_moov+default_base_moof+frag_keyframe+skip_trailer"


def av1_codec(data, movie, bit_depth):
    boxes = [movie]
    for kind, skip in (
        (b"trak", 0), (b"mdia", 0), (b"minf", 0), (b"stbl", 0),
        (b"stsd", 0), (b"av01", 8), (b"av1C", 78),
    ):
        boxes = [
            child
            for parent in boxes
            for child in _boxes(data, parent.payload + skip, parent.end)
            if child.kind == kind
        ]
    if len(boxes) != 1:
        raise ValueError("Expected one AV1 decoder configuration in the MP4 fixture")
    config = boxes[0]
    header = data[config.payload:config.end]
    if len(header) < 4 or header[0] != 0x81:
        raise ValueError("Invalid AV1 decoder configuration")
    profile, level = header[1] >> 5, header[1] & 0x1F
    tier = "H" if header[2] & 0x80 else "M"
    depth = 10 if header[2] & 0x40 else 8
    # Require Main profile, 4:2:0 chroma, and the selected bit depth.
    if profile != 0 or header[2] & 0x3C != 0x0C or depth != bit_depth:
        raise ValueError(f"Expected AV1 Main 4:2:0 with {bit_depth}-bit samples")
    return f"av01.{profile}.{level:02}{tier}.{depth:02}"


def generate(directory, ffmpeg, bit_depth, webm):
    raw = directory / "frames.rgb"
    source = directory / "source.mp4"
    light, dark = (frame(color) for color in CENTER_COLORS)
    # The marker changes every 833 ms, across several backbuffer probe samples.
    raw.write_bytes((light * 10 + dark * 10) * 3)
    pixel_format = "yuv420p10le" if bit_depth == 10 else "yuv420p"
    width, height = SIZE
    _encode(ffmpeg, [
        "-f", "rawvideo", "-pixel_format", "rgb24", "-video_size", f"{WIDTH}x{HEIGHT}",
        "-framerate", str(RATE), "-i", str(raw),
        "-vf", f"scale={width}:{height}:flags=neighbor:out_color_matrix=bt601:out_range=tv",
        "-colorspace", "smpte170m", "-color_primaries", "smpte170m", "-color_trc", "smpte170m",
        "-color_range", "tv", "-pix_fmt", pixel_format,
        "-c:v", "libaom-av1", "-profile:v", "0", "-cpu-used", "6", "-crf", "22",
        "-b:v", "0", "-lag-in-frames", "0", "-threads:v", "2",
        "-g", str(RATE), "-keyint_min", str(RATE),
        "-movflags", FRAGMENT_FLAGS, "-f", "mp4",
    ], source)
    data = source.read_bytes()
    boxes = list(_boxes(data, 0, len(data)))
    first = next((index for index, box in enumerate(boxes) if box.kind == b"moof"), len(boxes))
    initialization = {box.kind: box for box in boxes[:first]}
    if not {b"ftyp", b"moov"}.issubset(initialization):
        raise ValueError("The AV1 MP4 fixture has incomplete initialization")
    codec = av1_codec(data, initialization[b"moov"], bit_depth)
    if webm:
        # Remux the same validated AV1 stream to keep both fixtures comparable.
        target = directory / "source.webm"
        _encode(ffmpeg, [
            "-i", str(source), "-map", "0:v:0", "-c:v", "copy", "-live", "1",
            "-cluster_time_limit", "1000", "-f", "webm",
        ], target)
        fixture = _webm(directory, "av1", codec, target.read_bytes())
        # The shared WebM splitter's usual fixtures also contain Opus.
        fixture["mime"] = f'video/webm; codecs="{codec}"'
    else:
        fragments = boxes[first:]
        if [box.kind for box in fragments] != [b"moof", b"mdat"] * (len(fragments) // 2):
            raise ValueError("Expected complete moof and mdat pairs in the AV1 MP4 fixture")
        fixture = _write_segments(
            directory, "av1", "mp4", "m4s", f'video/mp4; codecs="{codec}"', data,
            [(moof.start, mdat.end) for moof, mdat in zip(fragments[::2], fragments[1::2], strict=True)],
        )
    names = (fixture["init"], *fixture["segments"])
    return fixture, {name: (directory / name).read_bytes() for name in names}


def active_sample(sample):
    video = sample.get("video")
    return isinstance(video, dict) and (
        (video.get("width"), video.get("height")) == SIZE
        and video.get("blobSource") is True
        and video.get("muted") is True
        and video.get("paused") is False
    )


def verdict(report):
    cpu = report["cpuControl"]
    keys = NATIVE_COUNTERS if cpu else NATIVE_COUNTERS + TRANSFER_ERRORS
    samples = report["nativeSamples"]
    for sample in samples:
        row = sample.get("nativeBuffers")
        if not isinstance(row, dict) or any(type(row.get(key)) is not int or row[key] < 0 for key in keys):
            return "invalid-native-counters"
        if cpu and (row["d3d11Interop"] or row["d3d11Convert"]):
            return "unexpected-gpu-presentation"
        if not cpu and any(row[key] for key in TRANSFER_ERRORS):
            return "interop-error"

    if not any(
        event.get("type") == "playing" and (event.get("width"), event.get("height")) == SIZE
        for event in report["pageEvents"]
    ):
        return "missing-playback"
    pixels = report["pixelSamples"]
    if not pixels:
        return "missing-pixels"
    phases = [
        (sample["elapsedMs"], phase) for sample in pixels
        if type(sample.get("elapsedMs")) is int and (phase := pixel_phase(sample)) is not None
    ]
    if not phases:
        return "incorrect-pixels"
    first_time, first_phase = phases[0]
    if not any(time > first_time and phase != first_phase for time, phase in phases[1:]):
        return "missing-motion"

    active = [sample["nativeBuffers"] for sample in samples if active_sample(sample)]
    if len(active) < 2:
        return "missing-native-samples"
    increasing = ("d3d11Av1",) if cpu else NATIVE_COUNTERS
    if not all(active[-1][key] > active[0][key] for key in increasing):
        return "stalled-native-counters"
    return "pass"


def collect(process, queue, probe_path, report):
    deadline = monotonic() + HOST_TIMEOUT
    offset = 0
    status = "missing-playback"
    while (remaining := deadline - monotonic()) > 0:
        try:
            event = queue.get(timeout=min(0.05, remaining))
        except Empty:
            pass
        else:
            report["pageEvents"].append(event)
            if event.get("type") in ("script-error", "media", "unsupported", "fixture"):
                return event["type"]
        for offset, event in probe_events(probe_path, offset):
            if event.get("event") == "pixels":
                report["pixelSamples"].append(event)
            elif event.get("event") == "sample":
                report["nativeSamples"].append(event)
            elif event.get("event") == "error":
                report["probeErrors"].append(event)
        if report["probeErrors"]:
            return "probe-error"
        status = verdict(report)
        if status in ("pass", "invalid-native-counters", "unexpected-gpu-presentation", "interop-error"):
            return status
        code = process.poll()
        if code is not None:
            report.update(exitCode=code, lastCheck=status)
            return "host-exited"
    return status


def run(args, report):
    if os.name != "nt":
        raise OSError("The AV1 fixture requires a Windows host")
    if not args.exe.is_file():
        raise FileNotFoundError(f"Host executable was not found: {args.exe}")
    with TemporaryDirectory(prefix="webrust2-av1-") as tmp:
        directory = Path(tmp).resolve()
        probe_path = directory / "probe.jsonl"
        fixture, media = generate(directory, args.ffmpeg, report["bitDepth"], args.webm)
        report["fixture"] = fixture
        queue = Queue(maxsize=32)
        with serve(test_page(fixture), media, queue) as url:
            command = [str(args.exe.resolve()), "--probe", "--muted", "--report", str(probe_path), url]
            gpu = "0" if args.cpu else "1"
            environment = {
                "WEBRUST2_FIXTURE_PIXELS": "1",
                "WEBRUST2_D3D11_INTEROP": gpu,
                "WEBRUST2_D3D11_CONVERT": gpu,
            }
            with (args.host_log.open("xb") if args.host_log else TemporaryFile()) as log:
                with patch.dict(os.environ, environment), _launch_windows(command, log, True) as process:
                    return collect(process, queue, probe_path, report)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--exe", required=True, type=Path, help="WebRust2 MSE host executable")
    parser.add_argument("--ffmpeg", default="ffmpeg", help="FFmpeg executable with libaom-av1")
    parser.add_argument("--ten-bit", action="store_true", help="Encode 10-bit AV1 Main")
    parser.add_argument("--webm", action="store_true", help="Use segmented WebM")
    parser.add_argument("--cpu", action="store_true", help="Disable D3D11 conversion and interop")
    parser.add_argument("--json", type=Path, help="Also save the result to this file")
    parser.add_argument("--host-log", type=Path, help="New local file for host stdout/stderr")
    args = parser.parse_args()

    start = monotonic()
    report = {
        "cpuControl": args.cpu, "bitDepth": 10 if args.ten_bit else 8,
        "container": "webm" if args.webm else "mp4", "expectedSize": SIZE,
        "pageEvents": [], "pixelSamples": [], "nativeSamples": [], "probeErrors": [],
    }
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
