r"""Check a live fMP4 H.264 resolution switch on an isolated Windows desktop.

From WebRust2, run:
  python mse/tests/adaptation.py --exe .\mse\target\release\webrust2-mse.exe
  python mse/tests/adaptation.py --exe .\mse\target\release\webrust2-mse.exe --cpu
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
from presentation import (
    CENTER_COLORS, CORNER_INDICES, CORNERS, HEIGHT, RATE, WIDTH,
    frame, matches_color, native_progress, probe_events,
)
from smoke import HERE
from telemetry import serve


FRAGMENT_SECONDS = 3
SIZES = ((WIDTH, HEIGHT), (WIDTH * 2, HEIGHT * 2))
MARKERS = (CENTER_COLORS, ((222, 48, 202), (35, 199, 212)))
MAX_CLOCK_GAP_MS = 750
MAX_PIXEL_GAP_MS = 1050  # The native backbuffer probe samples every 320 ms.


def generate(directory, ffmpeg):
    variants = []
    media = {}
    for name, size, colors in zip(("initial", "target"), SIZES, MARKERS, strict=True):
        variant = directory / name
        variant.mkdir()
        raw = variant / "frames.rgb"
        source = variant / "encoded.mp4"
        width, height = size
        # Each center color lasts 500 ms, long enough for the backbuffer probe.
        phases = tuple(frame(color) for color in colors)
        raw.write_bytes(b"".join(phase * (RATE // 2) for phase in phases) * (2 * FRAGMENT_SECONDS))
        key_interval = str(RATE * FRAGMENT_SECONDS)
        _encode(ffmpeg, [
            "-f", "rawvideo", "-pixel_format", "rgb24", "-video_size", f"{WIDTH}x{HEIGHT}",
            "-framerate", str(RATE), "-i", str(raw),
            "-vf", f"scale={width}:{height}:out_color_matrix=bt601:out_range=tv",
            "-colorspace", "smpte170m", "-color_range", "tv", *_AVC,
            "-g", key_interval, "-keyint_min", key_interval,
            "-movflags", "+empty_moov+default_base_moof+frag_keyframe+skip_trailer", "-f", "mp4",
        ], source)
        # The shared splitter checks for multiple complete fragments. Serve only
        # the first one, which starts at zero with an independent keyframe.
        fixture = _mp4(variant, "video", source.read_bytes())
        init, segment = f"{name}-init.mp4", f"{name}-01.m4s"
        media[init] = (variant / fixture["init"]).read_bytes()
        media[segment] = (variant / fixture["segments"][0]).read_bytes()
        variants.append({"size": size, "mime": fixture["mime"], "init": init, "segment": segment})
    if variants[0]["mime"] != variants[1]["mime"]:
        raise ValueError("The two H.264 variants must declare the same codec")
    if media[variants[0]["init"]] == media[variants[1]["init"]]:
        raise ValueError("The handover requires a fresh H.264 initialization segment")
    return variants, media


def test_page(variants):
    harness = (HERE / "harness.js").read_text(encoding="utf-8")
    config = json.dumps({
        "variants": variants, "fragmentSeconds": FRAGMENT_SECONDS,
        "rangeTolerance": 1 / RATE, "maxClockGapMs": MAX_CLOCK_GAP_MS,
    })
    return """<!doctype html>
<meta charset="utf-8">
<title>WebRust2 adaptive resolution fixture</title>
<style>
  html, body { margin: 0; padding: 0; overflow: hidden; background: #000; }
  video { display: block; width: 100vw; height: 100vh; object-fit: fill; }
</style>
<video muted playsinline></video>
<script>
""" + harness + """
</script>
<script>
const ranges = buffered => Array.from({ length: buffered.length }, (_, i) => [
  buffered.start(i), buffered.end(i),
]);
const dimensions = video => [video.videoWidth, video.videoHeight];
const sameSize = (size, expected) => size[0] === expected[0] && size[1] === expected[1];

async function adapt({ variants, fragmentSeconds, rangeTolerance, maxClockGapMs }) {
  const [initial, target] = variants;
  await report({ type: 'boot' });
  if (typeof MediaSource !== 'function' || !MediaSource.isTypeSupported(initial.mime)) {
    throw failure('unsupported', initial.mime);
  }
  const video = document.querySelector('video');
  video.muted = true;
  const snapshot = () => ({ size: dimensions(video), currentTime: video.currentTime,
    totalVideoFrames: video.getVideoPlaybackQuality?.().totalVideoFrames ?? null });
  const resizes = [];
  const interruptions = [];
  video.addEventListener('resize', () => {
    const state = snapshot();
    resizes.push(state);
    report({ type: 'resize', ...state });
  });
  video.addEventListener('error', () => report({ type: 'media', code: video.error?.code }));
  for (const type of ['waiting', 'stalled', 'seeking']) {
    video.addEventListener(type, () => interruptions.push({ type, currentTime: video.currentTime }));
  }

  // Preload bytes to isolate the media transition from network timing.
  const data = await Promise.all(variants.flatMap(({ init, segment }) => [init, segment]).map(bytes));
  const source = new MediaSource();
  let opened = false;
  source.addEventListener('sourceopen', () => { opened = true; }, { once: true });
  const url = URL.createObjectURL(source);
  video.src = url;
  await until(() => opened, 'Missing sourceopen', 2000);
  const buffer = source.addSourceBuffer(initial.mime);
  const appended = [];
  async function append(index, filename) {
    const events = [];
    const types = ['updatestart', 'update', 'error', 'abort', 'updateend'];
    const record = event => events.push(event.type);
    for (const type of types) buffer.addEventListener(type, record);
    try {
      buffer.appendBuffer(data[index]);
      await until(() => events.includes('updateend'), filename + ' missing updateend', 1500);
      if (buffer.updating || events.join(',') !== 'updatestart,update,updateend') {
        throw failure('append-failed', filename + ': ' + events.join(','));
      }
      appended.push(filename);
    } finally {
      for (const type of types) buffer.removeEventListener(type, record);
    }
  }
  function continuous(buffered, end) {
    const found = ranges(buffered);
    if (found.length !== 1 || Math.abs(found[0][0]) > rangeTolerance ||
        Math.abs(found[0][1] - end) > rangeTolerance) {
      throw failure('discontinuous-buffer', JSON.stringify(found));
    }
    return found;
  }

  await append(0, initial.init);
  await append(1, initial.segment);
  const initialRange = continuous(buffer.buffered, fragmentSeconds);
  let playing = false;
  let playError;
  video.play().then(() => { playing = true; }, error => { playError = error; });
  await until(() => playError || video.error || (
    playing && sameSize(dimensions(video), initial.size) && video.currentTime >= 0.8
  ), 'Initial representation did not play', 2000);
  if (playError) throw playError;
  if (video.error) throw failure('media', video.error.message || 'Initial video playback failed');
  const before = snapshot();
  const handover = initialRange[0][1];
  check(before.currentTime < handover - 0.75, 'Handover append began too late');
  report({ type: 'initial', ...before, buffered: initialRange });

  buffer.timestampOffset = handover;
  await append(2, target.init);
  await append(3, target.segment);
  check(Math.abs(buffer.timestampOffset - handover) <= rangeTolerance,
    'Unexpected timestampOffset after appending the target');
  const buffered = continuous(buffer.buffered, handover + fragmentSeconds);
  const mediaBuffered = continuous(video.buffered, handover + fragmentSeconds);
  report({ type: 'appended', appended, timestampOffset: buffer.timestampOffset, buffered, mediaBuffered });
  check(video.currentTime < handover - 0.5, 'Target was not buffered ahead of the handover');

  let lastClock = video.currentTime;
  let lastAdvance = performance.now();
  let maxClockGap = 0;
  try {
    await until(() => {
      const clock = video.currentTime;
      const now = performance.now();
      if (clock - lastClock >= 0.025) {
        if (clock >= handover - 0.5 && lastClock <= handover + 0.5) {
          maxClockGap = Math.max(maxClockGap, now - lastAdvance);
        }
        lastClock = clock;
        lastAdvance = now;
      }
      return clock >= handover + 1.2 && sameSize(dimensions(video), target.size);
    }, 'Playback or resize stalled at the handover', 4500);
  } catch (error) {
    report({ type: 'handover-state', ...snapshot(), handover, maxClockGapMs: maxClockGap, interruptions });
    if (error.category === 'timeout') throw failure('handover-timeout', error.message);
    throw error;
  }

  const after = snapshot();
  const resized = resizes.find(({ size, currentTime }) => sameSize(size, target.size) &&
    currentTime >= handover - 0.5 && currentTime <= handover + 0.75);
  check(resized, 'Missing resize to the target dimensions at the handover');
  check(video.currentSrc === url && document.querySelectorAll('video').length === 1 &&
    document.querySelector('video') === video && !video.paused && !video.error &&
    !interruptions.some(event => event.type === 'seeking'), 'Playback element or source changed');
  await report({ type: 'handover', after, resized, handover, maxClockGapMs: maxClockGap, interruptions });
  if (maxClockGap > maxClockGapMs) throw failure('clock-stall', 'Media clock stalled at the handover');
  await report({ type: 'done' });
}

adapt(""" + config + """).catch(error => {
  report({ type: 'failed', category: error.category || 'script-error', message: String(error) });
});
</script>
"""


def pixel_marker(event):
    pixels = event.get("rgb")
    if not (
        isinstance(pixels, list) and len(pixels) == 9
        and all(matches_color(pixels[index], color) for index, color in zip(CORNER_INDICES, CORNERS))
    ):
        return None
    return next((
        (variant, phase) for variant, colors in enumerate(MARKERS)
        for phase, color in enumerate(colors) if matches_color(pixels[4], color)
    ), None)


def pixel_progress(samples):
    initial = []
    target = []
    for sample in samples:
        elapsed = sample.get("elapsedMs")
        marker = pixel_marker(sample)
        if type(elapsed) is int and marker is not None:
            variant, phase = marker
            (initial if variant == 0 else target).append((elapsed, phase))
    if not initial or not target:
        return "missing-presentation"
    gap = target[0][0] - initial[-1][0]
    if gap <= 0:
        return "out-of-order-presentation"
    if gap > MAX_PIXEL_GAP_MS:
        return "presentation-stall"
    if len({phase for _, phase in initial}) < 2 or len({phase for _, phase in target}) < 2:
        return "missing-motion"
    return "pass"


def sample_matches(event, handover):
    video = event.get("video")
    if not (
        event.get("videoCount") == 1
        and isinstance(video, dict) and video.get("blobSource") is True
        and video.get("muted") is True and video.get("paused") is False
        and video.get("errorCode") is None
        and type(video.get("currentTime")) in (int, float)
    ):
        return None
    size = video.get("width"), video.get("height")
    if size == SIZES[0] and 0.0 < video["currentTime"] < handover:
        return 0
    if size == SIZES[1] and video["currentTime"] >= handover:
        return 1
    return None


def verdict(report):
    page = report["pageEvents"]
    if not page or page[0].get("type") != "boot" or page[-1].get("type") != "done":
        return "incomplete-handover"
    handover = next((event.get("handover") for event in page if event.get("type") == "handover"), None)
    if type(handover) not in (int, float):
        return "invalid-handover"
    pixels = pixel_progress(report["pixelSamples"])
    if pixels != "pass":
        return pixels
    samples = [
        (variant, event) for event in report["nativeSamples"]
        if (variant := sample_matches(event, handover)) is not None
    ]
    if not samples or samples[0][0] != 0 or samples[-1][0] != 1:
        return "missing-native-resize-samples"
    return native_progress([event for _, event in samples], report["cpuControl"])


def collect(process, queue, probe_path, report, timeout):
    deadline = monotonic() + timeout
    buckets = {"pixels": "pixelSamples", "sample": "nativeSamples", "error": "probeErrors"}
    offset = 0
    status = "incomplete-handover"
    while (remaining := deadline - monotonic()) > 0:
        for offset, event in probe_events(probe_path, offset):
            bucket = buckets.get(event.get("event"))
            if bucket:
                report[bucket].append(event)
        status = verdict(report)
        if status in ("pass", "presentation-stall", "out-of-order-presentation", "unexpected-interop"):
            return status
        code = process.poll()
        if code is not None:
            report.update(exitCode=code, lastCheck=status)
            return "host-exited"
        try:
            event = queue.get(timeout=min(0.05, remaining))
        except Empty:
            continue
        report["pageEvents"].append(event)
        kind = event.get("type")
        if kind == "failed":
            return event.get("category") or "script-error"
        if kind in ("script-error", "media"):
            return kind
    return status if report["pageEvents"] else "no-telemetry"


def run(args, report):
    if os.name != "nt":
        raise OSError("The adaptation fixture requires a Windows host")
    if not args.exe.is_file():
        raise FileNotFoundError(f"Host executable was not found: {args.exe}")
    with TemporaryDirectory(prefix="webrust2-adaptation-") as tmp:
        directory = Path(tmp).resolve()
        probe_path = directory / "probe.jsonl"
        variants, media = generate(directory, args.ffmpeg)
        report["variants"] = variants
        queue = Queue(maxsize=32)
        with serve(test_page(variants), media, queue) as url:
            command = [str(args.exe.resolve()), "--probe", "--muted", "--report", str(probe_path), url]
            environment = {
                "WEBRUST2_FIXTURE_PIXELS": "1",
                "WEBRUST2_D3D11_INTEROP": "0" if args.cpu else "1",
                "WEBRUST2_D3D11_CONVERT": "0" if args.cpu else "1",
            }
            with (args.host_log.open("xb") if args.host_log else TemporaryFile()) as log:
                with patch.dict(os.environ, environment), _launch_windows(command, log, True) as process:
                    return collect(process, queue, probe_path, report, args.timeout)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--exe", required=True, type=Path, help="WebRust2 MSE host executable")
    parser.add_argument("--ffmpeg", default="ffmpeg", help="FFmpeg executable with libx264")
    parser.add_argument("--cpu", action="store_true", help="Disable D3D11 conversion and interop")
    parser.add_argument("--timeout", type=float, default=8, help="Host timeout in seconds")
    parser.add_argument("--json", type=Path, help="Also save the result to this file")
    parser.add_argument("--host-log", type=Path, help="New local file for host stdout/stderr")
    args = parser.parse_args()
    if not math.isfinite(args.timeout) or args.timeout <= 0:
        parser.error("--timeout must be finite and positive")

    start = monotonic()
    report = {
        "cpuControl": args.cpu, "pageEvents": [], "pixelSamples": [], "nativeSamples": [], "probeErrors": [],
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
