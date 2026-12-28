r"""Check Windows MSE presentation with an isolated, synthetic H.264 fixture.

From WebRust2, run:
  python mse/tests/presentation.py --exe .\mse\target\release\webrust2-mse.exe
  python mse/tests/presentation.py --exe .\mse\target\release\webrust2-mse.exe --cpu
  python mse/tests/presentation.py --exe .\mse\target\release\webrust2-mse.exe --staging
  python mse/tests/presentation.py --exe .\mse\target\release\webrust2-mse.exe --angle-direct
  python mse/tests/presentation.py --exe .\mse\target\release\webrust2-mse.exe --angle-copy
  python mse/tests/presentation.py --exe .\mse\target\release\webrust2-mse.exe --angle-converter
  python mse/tests/presentation.py --exe .\mse\target\release\webrust2-mse.exe --wgl-direct
  python mse/tests/presentation.py --exe .\mse\target\release\webrust2-mse.exe --wgl-redraw
"""

import argparse
import json
import math
import os
from pathlib import Path
from queue import Empty, Queue
from tempfile import TemporaryDirectory, TemporaryFile
from time import monotonic
from unittest.mock import patch

from fixtures import _AVC, _encode, _mp4
from host_process import _launch_windows
from smoke import HERE
from telemetry import serve


# BGRA rows are 648 bytes before D3D11 pitch alignment.
WIDTH, HEIGHT, RATE = 162, 90, 12
CORNERS = ((228, 45, 44), (42, 212, 65), (46, 75, 224), (238, 210, 43))
CENTER_COLORS = ((237, 237, 237), (17, 17, 17))
CORNER_INDICES = (0, 2, 6, 8)
CHANNEL_TOLERANCE = 40
NATIVE_COUNTERS = ("d3d11Avc", "d3d11Convert", "d3d11Interop")


def dimensions(wgl_mode, angle_mode=None):
    # A direct import exposes the entire texture and requires a visible extent
    # that matches the converter allocation. Keep the padded control intact.
    return (160, 96) if wgl_mode == "direct" or angle_mode == "converter" else (WIDTH, HEIGHT)


def frame(center, width=WIDTH, height=HEIGHT):
    rows = []
    for y in range(height):
        left, right = CORNERS[:2] if y < height // 2 else CORNERS[2:]
        row = bytearray(bytes(left) * (width // 2) + bytes(right) * (width // 2))
        if height // 2 - 8 <= y < height // 2 + 8:
            row[(width // 2 - 16) * 3:(width // 2 + 16) * 3] = bytes(center) * 32
        rows.append(row)
    return b"".join(rows)


def generate(directory, ffmpeg, width=WIDTH, height=HEIGHT):
    raw = directory / "source.rgb"
    container = directory / "source.mp4"
    light, dark = (frame(center, width, height) for center in CENTER_COLORS)
    # Alternate every ten frames for five seconds, across several probe samples.
    raw.write_bytes((light * 10 + dark * 10) * 3)
    _encode(ffmpeg, [
        "-f", "rawvideo", "-pixel_format", "rgb24", "-video_size", f"{width}x{height}",
        "-framerate", str(RATE), "-i", str(raw),
        "-vf", "scale=out_color_matrix=bt601:out_range=tv",
        "-colorspace", "smpte170m", "-color_range", "tv", *_AVC,
        "-movflags", "+empty_moov+default_base_moof+frag_keyframe+skip_trailer", "-f", "mp4",
    ], container)
    fixture = _mp4(directory, "video", container.read_bytes())
    names = (fixture["init"], *fixture["segments"])
    return fixture, {name: (directory / name).read_bytes() for name in names}


def test_page(fixture, redraw=False):
    harness = (HERE / "harness.js").read_text(encoding="utf-8")
    animation = """
  video { animation: fixture-redraw 183ms linear infinite alternate; }
  @keyframes fixture-redraw { to { transform: translateX(1px); } }
""" if redraw else ""
    return """<!doctype html>
<meta charset="utf-8">
<title>WebRust2 presentation fixture</title>
<style>
  html, body { margin: 0; padding: 0; overflow: hidden; background: #000; }
  video { display: block; border: 0; width: 100vw; height: 100vh; object-fit: fill; }
""" + animation + """
</style>
<video muted autoplay playsinline></video>
<script>
""" + harness + """
</script>
<script>
const nextEvent = (target, name) => new Promise(resolve => {
  target.addEventListener(name, resolve, { once: true });
});

async function present(fixture) {
  await report({ type: 'boot' });
  if (typeof MediaSource !== 'function' || !MediaSource.isTypeSupported(fixture.mime)) {
    throw failure('unsupported', fixture.mime);
  }

  const video = document.querySelector('video');
  video.muted = true;
  video.addEventListener('error', () => report({ type: 'media', code: video.error?.code }));
  const source = new MediaSource();
  const opened = nextEvent(source, 'sourceopen');
  video.src = URL.createObjectURL(source);
  await opened;

  const buffer = source.addSourceBuffer(fixture.mime);
  buffer.addEventListener('error', () => report({ type: 'media', message: 'SourceBuffer error' }));
  const segments = await Promise.all([fixture.init, ...fixture.segments].map(bytes));
  for (const segment of segments) {
    const updated = nextEvent(buffer, 'updateend');
    buffer.appendBuffer(segment);
    await updated;
  }
  source.endOfStream();
  await video.play();
  await report({ type: 'playing', width: video.videoWidth, height: video.videoHeight });
}

present(""" + json.dumps(fixture) + """).catch(error => {
  report({ type: error.category || 'script-error', message: String(error) });
});
</script>
"""


def probe_events(path, offset):
    try:
        stream = path.open("rb")
    except FileNotFoundError:
        return
    with stream:
        stream.seek(offset)
        while (line := stream.readline()).endswith(b"\n"):
            event = json.loads(line)
            if not isinstance(event, dict):
                raise ValueError("Invalid probe JSONL event")
            yield stream.tell(), event


def matches_color(pixel, expected):
    return isinstance(pixel, list) and len(pixel) == 3 and all(
        type(channel) is int and 0 <= channel <= 255 and abs(channel - target) <= CHANNEL_TOLERANCE
        for channel, target in zip(pixel, expected, strict=True)
    )


def pixel_phase(event):
    pixels = event.get("rgb")
    dimensions = event.get("width"), event.get("height")
    if not (
        isinstance(pixels, list) and len(pixels) == 9
        and all(type(size) is int and size > 0 for size in dimensions)
        and all(matches_color(pixels[index], color) for index, color in zip(CORNER_INDICES, CORNERS))
    ):
        return None
    return next((phase for phase, color in enumerate(CENTER_COLORS) if matches_color(pixels[4], color)), None)


def active_native_sample(event, size=(WIDTH, HEIGHT)):
    video = event.get("video")
    return isinstance(video, dict) and (
        (video.get("width"), video.get("height")) == size
        and video.get("blobSource") is True
        and video.get("muted") is True
        and video.get("paused") is False
    )


def native_progress(samples, cpu, require_bridge_reuse=True):
    keys = ("d3d11Avc", "d3d11Interop") if cpu else NATIVE_COUNTERS
    counters = [sample.get("nativeBuffers") for sample in samples]
    observed = [row for row in counters if isinstance(row, dict) and all(
        type(row.get(key)) is int and row[key] >= 0 for key in keys
    )]
    if cpu and any(row["d3d11Interop"] != 0 for row in observed):
        return "unexpected-interop"
    if len(observed) < 2:
        return "missing-native-samples"
    first, latest = observed[0], observed[-1]
    if not cpu:
        if any(latest.get(key) != 0 for key in (
            "failedTransfers", "failedUnlocks", "failedRegistrations",
            "surfaceReadbacks", "interopFallbacks",
        )):
            return "interop-error"
        if require_bridge_reuse and (
            not 1 <= latest.get("createdTextures", 0) <= 3 or latest.get("reusedTextures", 0) < 1
        ):
            return "no-bounded-reuse"
    increasing = ("d3d11Avc",) if cpu else NATIVE_COUNTERS
    if not all(latest[key] > first[key] for key in increasing):
        return "stalled-native-counters"
    return "pass"


def staging_progress(samples):
    counts = ("d3d11Avc", "d3d11Convert", "surfaceReadbacks", "interopFallbacks", "paddedMappedUploads")
    bridge = ("d3d11Interop", "createdTextures", "reusedTextures", "sameFrameHits")
    observed = [sample.get("nativeBuffers") for sample in samples]
    if len(observed) < 2 or any(
        not isinstance(row, dict)
        or any(type(row.get(key)) is not int or row[key] < 0 for key in (*counts, *bridge))
        for row in observed
    ):
        return "missing-staging-samples"
    if any(row[key] != 0 for row in observed for key in bridge):
        return "unexpected-interop"
    if any(not 0 <= row["paddedMappedUploads"] <= row["surfaceReadbacks"] <= row["interopFallbacks"]
           for row in observed):
        return "inconsistent-staging-counters"
    first, latest = observed[0], observed[-1]
    if not all(latest[key] > first[key] for key in counts):
        return "stalled-staging-counters"
    return "pass"


def angle_progress(samples, mode):
    modes = {
        "direct": ("angleDirectUnlocks", "angleLocalCopies"),
        "copy": ("angleLocalCopies", "angleDirectUnlocks"),
    }
    expected, unexpected = modes[mode]
    checked = (expected, unexpected, "angleDirectFallbacks")
    observed = [sample.get("nativeBuffers") for sample in samples]
    if len(observed) < 2 or any(
        not isinstance(row, dict) or any(type(row.get(key)) is not int or row[key] < 0 for key in checked)
        for row in observed
    ):
        return "missing-angle-counters"
    if any(row[unexpected] or row["angleDirectFallbacks"] for row in observed):
        return "unexpected-angle-path"
    progress = [row[expected] for row in observed]
    if any(second < first for first, second in zip(progress, progress[1:])):
        return "reset-angle-counters"
    if progress[-1] <= progress[0]:
        return "stalled-angle-counters"
    return "pass"


def converter_progress(samples):
    moving = ("angleConverterTextureUnlocks", "angleDirectUnlocks", "d3d11Interop")
    idle = ("angleLocalCopies", "angleDirectFallbacks", "producerCopies",
            "createdTextures", "reusedTextures", "surfaceReadbacks", "interopFallbacks")
    observed = [sample.get("nativeBuffers") for sample in samples]
    if len(observed) < 2 or any(
        not isinstance(row, dict) or any(type(row.get(key)) is not int or row[key] < 0 for key in (*moving, *idle))
        for row in observed
    ):
        return "missing-converter-texture-counters"
    if any(row[key] for row in observed for key in idle):
        return "unexpected-converter-texture-transfer"
    if any(len({row[key] for key in moving}) != 1 for row in observed):
        return "inconsistent-converter-texture-counters"
    counts = [row[moving[0]] for row in observed]
    if any(second < first for first, second in zip(counts, counts[1:])):
        return "reset-angle-counters"
    return "pass" if counts[-1] > counts[0] else "stalled-angle-counters"


def wgl_progress(samples, mode):
    path = ("wglDirectImports", "producerCopies", "sameFrameHits")
    errors = ("failedTransfers", "failedUnlocks", "failedRegistrations",
              "surfaceReadbacks", "interopFallbacks")
    allocations = ("createdTextures", "reusedTextures")
    checked = (*NATIVE_COUNTERS, *path, *errors, *allocations)
    observed = [sample.get("nativeBuffers") for sample in samples]
    if len(observed) < 2 or any(
        not isinstance(row, dict)
        or any(type(row.get(key)) is not int or row[key] < 0 for key in checked)
        for row in observed
    ):
        return "missing-wgl-counters"
    if any("angleLocalCopies" in row or "angleDirectUnlocks" in row for row in observed):
        return "unexpected-angle-path"
    if any(row[key] for row in observed for key in errors):
        return "interop-error"
    if any(second[key] < first[key] for first, second in zip(observed, observed[1:]) for key in checked):
        return "reset-wgl-counters"
    if mode == "direct":
        forbidden = ("producerCopies", "sameFrameHits", *allocations)
        advancing = (*NATIVE_COUNTERS, "wglDirectImports")
    else:
        forbidden = ("wglDirectImports",)
        advancing = (*NATIVE_COUNTERS, "producerCopies", "sameFrameHits")
    if any(row[key] for row in observed for key in forbidden):
        return "unexpected-wgl-path"
    # The WGL paint and probe reads run on the same host event loop. Each
    # successful WGL lock must account for exactly one of these paths.
    if any(row["d3d11Interop"] != sum(row[key] for key in path) for row in observed):
        return "inconsistent-wgl-counters"
    first, latest = observed[0], observed[-1]
    if not all(latest[key] > first[key] for key in advancing):
        return "stalled-wgl-counters"
    return "pass"


def verdict(report):
    wgl_mode = report.get("wglMode")
    angle_mode = report.get("angleMode")
    size = dimensions(wgl_mode, angle_mode)
    if not any(
        event.get("type") == "playing" and (event.get("width"), event.get("height")) == size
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
    if report["stagingControl"]:
        return staging_progress(report["nativeSamples"])
    samples = report["nativeSamples"]
    if wgl_mode == "direct":
        return wgl_progress(samples, wgl_mode)
    native = native_progress(samples, report["cpuControl"], require_bridge_reuse=angle_mode != "converter")
    if native == "pass" and angle_mode == "converter":
        return converter_progress(samples)
    if native == "pass" and angle_mode:
        return angle_progress(samples, angle_mode)
    if native == "pass" and wgl_mode == "redraw":
        return wgl_progress(samples, wgl_mode)
    return native


def collect(process, queue, probe_path, report, timeout):
    deadline = monotonic() + timeout
    offset = 0
    status = "missing-playback"
    size = dimensions(report.get("wglMode"), report.get("angleMode"))
    while (remaining := deadline - monotonic()) > 0:
        for offset, event in probe_events(probe_path, offset):
            if event.get("event") == "pixels":
                report["pixelSamples"].append(event)
            elif event.get("event") == "sample" and active_native_sample(event, size):
                report["nativeSamples"].append(event)
            elif event.get("event") == "error":
                report["probeErrors"].append(event)
        status = verdict(report)
        if status in (
            "pass", "unexpected-interop", "unexpected-angle-path", "reset-angle-counters",
            "unexpected-wgl-path", "reset-wgl-counters", "inconsistent-wgl-counters",
            "unexpected-converter-texture-transfer", "inconsistent-converter-texture-counters",
        ):
            return status
        code = process.poll()
        if code is not None:
            report["exitCode"] = code
            report["lastCheck"] = status
            return "host-exited"
        try:
            event = queue.get(timeout=min(0.05, remaining))
        except Empty:
            continue
        report["pageEvents"].append(event)
        if event.get("type") in ("script-error", "media", "unsupported", "fixture"):
            return event["type"]
    return status


def run(args, report):
    if os.name != "nt":
        raise OSError("The presentation fixture requires a Windows host")
    if not args.exe.is_file():
        raise FileNotFoundError(f"Host executable was not found: {args.exe}")
    with TemporaryDirectory(prefix="webrust2-presentation-") as tmp:
        directory = Path(tmp).resolve()
        probe_path = directory / "probe.jsonl"
        fixture, media = generate(directory, args.ffmpeg, *dimensions(args.wgl_mode, args.angle_mode))
        queue = Queue(maxsize=32)
        with serve(test_page(fixture, redraw=args.wgl_mode == "redraw"), media, queue) as url:
            command = [str(args.exe.resolve()), "--probe", "--muted", "--report", str(probe_path), url]
            env = {
                "WEBRUST2_FIXTURE_PIXELS": "1",
                "WEBRUST2_D3D11_INTEROP": "0" if args.cpu else "1",
                "WEBRUST2_FIXTURE_UPLOAD": "1" if args.staging else "0",
                "WEBRUST2_WGL_DIRECT": "1" if args.wgl_mode == "direct" else "0",
                "WEBRUST2_ANGLE_CONVERTER_SHARE": "1" if args.angle_mode == "converter" else "0",
            }
            with (args.host_log.open("xb") if args.host_log else TemporaryFile()) as log:
                with patch.dict(os.environ, env):
                    if args.angle_mode == "copy":
                        os.environ["WEBRUST2_ANGLE_DIRECT"] = "0"
                    elif args.angle_mode in ("direct", "converter"):
                        os.environ["WEBRUST2_ANGLE_DIRECT"] = "1"
                    with _launch_windows(command, log, True) as process:
                        return collect(process, queue, probe_path, report, args.timeout)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--exe", required=True, type=Path, help="WebRust2 MSE host executable")
    parser.add_argument("--ffmpeg", default="ffmpeg", help="FFmpeg executable with libx264")
    controls = parser.add_mutually_exclusive_group()
    controls.add_argument("--cpu", action="store_true", help="Verify playback with interop disabled")
    controls.add_argument("--staging", action="store_true", help="Verify ANGLE upload from a mapped D3D11 frame")
    controls.add_argument(
        "--angle-direct", dest="angle_mode", action="store_const", const="direct",
        help="Require direct ANGLE sampling of the legacy shared-copy texture",
    )
    controls.add_argument(
        "--angle-copy", dest="angle_mode", action="store_const", const="copy",
        help="Require the explicitly selected copied ANGLE path",
    )
    controls.add_argument(
        "--angle-converter", dest="angle_mode", action="store_const", const="converter",
        help="Require direct sampling of the original D3D11 converter texture",
    )
    controls.add_argument(
        "--wgl-direct", dest="wgl_mode", action="store_const", const="direct",
        help="Require direct converter texture sampling on a WGL host",
    )
    controls.add_argument(
        "--wgl-redraw", dest="wgl_mode", action="store_const", const="redraw",
        help="Require copy-free same-frame redraws on the copied WGL path",
    )
    parser.add_argument("--timeout", type=float, default=8, help="Host timeout in seconds")
    parser.add_argument("--json", type=Path, help="Also save the result to this file")
    parser.add_argument("--host-log", type=Path, help="New local file for host stdout/stderr")
    args = parser.parse_args()
    if not math.isfinite(args.timeout) or args.timeout <= 0:
        parser.error("--timeout must be finite and positive")

    start = monotonic()
    report = {
        "cpuControl": args.cpu, "stagingControl": args.staging, "angleMode": args.angle_mode,
        "wglMode": args.wgl_mode,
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
