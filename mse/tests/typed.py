"""Check typed VP9 and AV1 WebM playback on an isolated Windows desktop."""

import argparse
import json
import math
import os
from pathlib import Path
from queue import Empty, Queue
from tempfile import TemporaryDirectory, TemporaryFile
from time import monotonic

from fixtures import _AUDIO, _VIDEO, _encode
from host_process import _launch_windows
from smoke import HERE
from telemetry import serve


CODECS = {"vp9": "vp09.00.41.08", "av1": "av01.0.04M.08"}
ENCODERS = {
    "vp9": ("libvpx-vp9", "-deadline", "realtime", "-cpu-used", "8"),
    "av1": ("libaom-av1", "-cpu-used", "8", "-lag-in-frames", "0"),
}


def generate(directory, ffmpeg):
    media = {}
    for name, encoder in ENCODERS.items():
        target = directory / f"{name}.webm"
        _encode(ffmpeg, [
            "-f", "lavfi", "-i", _VIDEO, "-f", "lavfi", "-i", _AUDIO,
            "-map", "0:v:0", "-map", "1:a:0", "-c:v", *encoder,
            "-profile:v", "0", "-pix_fmt", "yuv420p", "-threads:v", "2", "-g", "12",
            "-c:a", "libopus", "-b:a", "48k", "-f", "webm",
        ], target)
        media[target.name] = target.read_bytes()
    return media


def test_page():
    scripts = "".join(
        "<script>\n" + (HERE / name).read_text(encoding="utf-8") + "\n</script>\n"
        for name in ("harness.js", "playback.js")
    )
    return """<!doctype html><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy"
      content="default-src 'none'; script-src 'unsafe-inline'; media-src 'self'; connect-src 'self'">
<title>Typed WebM playback</title><body>
""" + scripts + "<script>\nconst codecs = " + json.dumps(CODECS) + """;
const webm = (codecs, kind = 'video') => `${kind}/webm; codecs="${codecs}"`;

async function playTyped(name, codec) {
  const video = document.createElement('video');
  video.muted = true;
  const source = document.createElement('source');
  source.src = `${name}.webm`;
  source.type = webm(`${codec}, opus`);
  let sourceFailed = false;
  source.addEventListener('error', () => { sourceFailed = true; });
  video.append(source);
  document.body.append(video);
  try {
    let playing = false;
    let playError;
    video.play().then(() => { playing = true; }, error => { playError = error; });
    const failed = () => sourceFailed || video.error || playError;
    const checkMedia = () => {
      if (failed()) throw failure('media', String(playError || video.error?.message || 'Source failed'));
    };
    await until(() => failed() || (playing && video.readyState >= 2), 'Playback did not start', 2000);
    checkMedia();
    check(video.getAttribute('src') === null && video.currentSrc === source.src,
      'The typed source was not selected');
    const { videoWidth, videoHeight, duration } = video;
    check(videoWidth === 160 && videoHeight === 90, 'Unexpected video dimensions');
    check(duration >= 3 && duration < 5, 'Unexpected video duration');

    const sample = frameProbe(video);
    const rendered = () => {
      const quality = video.getVideoPlaybackQuality?.();
      return quality ? quality.totalVideoFrames - quality.droppedVideoFrames : 0;
    };
    const startFrames = rendered();
    const startTime = video.currentTime;
    let canvas;
    let frameDelta;
    await until(() => {
      if (failed()) return true;
      if (video.currentTime - startTime < 0.3) return false;
      frameDelta = rendered() - startFrames;
      canvas = sample();
      return frameDelta >= 2 || (canvas.changedPixels >= 3 && canvas.coloredPixels >= 10);
    }, 'Video frames did not advance', 1500);
    checkMedia();
    return { sourceType: source.type, videoWidth, videoHeight, duration,
      mediaDelta: video.currentTime - startTime, frameDelta, canvas };
  } finally {
    video.pause();
    source.remove();
    video.load();
    video.remove();
  }
}

async function run() {
  const probe = document.createElement('video');
  const supported = ['vp9', ...Object.values(codecs).flatMap(codec => [codec, `${codec}, opus`])];
  const unsupported = [
    'vp09.00.41.09', 'vp09.00.xx.08', 'av01.0.04X.08', 'av01.0.04M.09',
    'vp09.00.41.08, unknown', 'av01.0.04M.08, unknown',
  ];
  const cases = [...supported.map(codec => [webm(codec), 'probably']),
    ...unsupported.map(codec => [webm(codec), '']),
    ...Object.values(codecs).map(codec => [webm(codec, 'audio'), ''])];
  const support = cases.map(([type, expected]) => ({ type, expected, actual: probe.canPlayType(type) }));
  await report({ type: 'support', cases: support });

  for (const [name, codec] of Object.entries(codecs)) {
    try {
      await report({ type: 'playing', name, ...await playTyped(name, codec) });
    } catch (error) {
      await report({ type: 'playback-error', name, message: String(error) });
    }
  }
  await report({ type: 'done' });
}

run().catch(error => report({ type: 'script-error', message: String(error) }));
</script>
"""


def collect(process, queue, report, timeout):
    deadline = monotonic() + timeout
    events = report["pageEvents"]
    while (remaining := deadline - monotonic()) > 0:
        try:
            event = queue.get(timeout=min(0.1, remaining))
        except Empty:
            if (code := process.poll()) is not None:
                report["exitCode"] = code
                return "host-exited"
            continue
        events.append(event)
        if event.get("type") == "script-error":
            return "script-error"
        if event.get("type") == "done":
            support = events[0].get("cases", [])
            if not support or any(case["actual"] != case["expected"] for case in support):
                return "type-mismatch"
            if [event["name"] for event in events if event.get("type") == "playing"] != list(CODECS):
                return "playback-failed"
            return "pass"
    return "timeout"


def run(args, report):
    if os.name != "nt":
        raise OSError("The typed WebM fixture requires a Windows host")
    if not args.exe.is_file():
        raise FileNotFoundError(f"Host executable was not found: {args.exe}")
    with TemporaryDirectory(prefix="webrust2-typed-") as tmp:
        media = generate(Path(tmp), args.ffmpeg)
    queue = Queue(maxsize=16)
    with serve(test_page(), media, queue) as url:
        command = [str(args.exe.resolve()), "--muted", url]
        with (args.host_log.open("xb") if args.host_log else TemporaryFile()) as log:
            with _launch_windows(command, log, isolated_desktop=True) as process:
                return collect(process, queue, report, args.timeout)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", required=True, type=Path, help="WebRust2 MSE host executable")
    parser.add_argument("--ffmpeg", default="ffmpeg", help="FFmpeg with libvpx-vp9, libaom-av1, and libopus")
    parser.add_argument("--timeout", type=float, default=8, help="Host timeout in seconds")
    parser.add_argument("--json", type=Path, help="Also save the result to this file")
    parser.add_argument("--host-log", type=Path, help="New local file for host stdout/stderr")
    args = parser.parse_args()
    if not math.isfinite(args.timeout) or args.timeout <= 0:
        parser.error("--timeout must be finite and positive")

    start = monotonic()
    report = {"pageEvents": []}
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
