"""Verify signed fMP4 timestamp offsets on an isolated Windows desktop."""

import argparse
import json
import math
import os
from pathlib import Path
from queue import Queue
from tempfile import TemporaryDirectory, TemporaryFile
from time import monotonic

from fixtures import generate
from host_process import launch
from smoke import HERE, collect
from telemetry import serve


CASE = "timestamp-offset"


def test_page(files):
    scripts = "".join(
        "<script>\n" + (HERE / name).read_text(encoding="utf-8") + "\n</script>"
        for name in ("harness.js", "playback.js")
    )
    return "<!doctype html><meta charset=utf-8><title>MSE timestamp offsets</title><body>" + scripts + """
<script>
function ranges(buffered) {
  return Array.from({ length: buffered.length }, (_, i) => [buffered.start(i), buffered.end(i)]);
}

function checkRanges(actual, expected, label) {
  check(actual.length === expected.length && actual.every((range, i) =>
    range.every((time, j) => Math.abs(time - expected[i][j]) <= 0.02)),
    label + ' expected ' + JSON.stringify(expected) + ', got ' + JSON.stringify(actual));
}

function renderedFrames(video) {
  const quality = video.getVideoPlaybackQuality?.();
  return quality ? quality.totalVideoFrames - quality.droppedVideoFrames : null;
}

// The shared harness dispatches custom playback cases through this function.
playback = async function offset(t) {
  const { video, ms } = t;
  const { init, segments } = t.files.video;
  const sb = t.add('video');
  check(sb.mode === 'segments', 'Expected segments mode');
  check(segments.length === 4, 'Expected three one-second GOPs and a half-second final GOP');
  await t.append(sb, init);

  sb.timestampOffset = -1;
  check(sb.timestampOffset === -1, 'The negative offset did not round-trip');
  // The first GOP lies wholly before the default append window. The second
  // begins at the mapped zero and must open a clean decode chain there.
  await t.append(sb, segments[0]);
  const discarded = ranges(sb.buffered);
  checkRanges(discarded, [], 'Negative GOP');
  await t.append(sb, segments[1]);
  const firstMapped = ranges(sb.buffered);
  checkRanges(firstMapped, [[0, 1]], 'First mapped GOP');
  await t.append(sb, segments[2]);
  const negative = ranges(sb.buffered);
  checkRanges(negative, [[0, 2]], 'Negative offset range');
  check(sb.timestampOffset === -1, 'Appending changed the negative offset');
  t.note('negative offset', { discarded, firstMapped, negative });

  sb.timestampOffset = 0.5;
  await t.append(sb, segments[3]);
  const positive = ranges(sb.buffered);
  const expected = [[0, 2], [3.5, 4]];
  checkRanges(positive, expected, 'Positive offset range');
  check(sb.timestampOffset === 0.5, 'The new positive offset did not persist');
  t.note('positive offset', { positive });
  ms.endOfStream();

  let playing = false;
  let playError;
  video.play().then(() => { playing = true; }, error => { playError = error; });
  await t.until(() => playError || video.error || (playing && video.readyState >= 2),
    'Video did not start at the mapped origin', 2000);
  if (playError) throw playError;
  if (video.error) throw failure('media', video.error.message || 'Playback error');
  check(video.videoWidth === 160 && video.videoHeight === 90, 'Unexpected video dimensions');
  const buffered = ranges(video.buffered);
  checkRanges(buffered, expected, 'Media element buffered range');
  const startTime = video.currentTime;
  check(startTime >= 0 && startTime < 0.6, 'Playback did not start in the first mapped GOP');
  const sample = frameProbe(video);
  const startFrames = renderedFrames(video);
  let canvas;
  let frameDelta;
  await t.until(() => {
    if (video.error) return true;
    if (video.currentTime - startTime < 0.3) return false;
    const currentFrames = renderedFrames(video);
    frameDelta = currentFrames === null || startFrames === null ? null : currentFrames - startFrames;
    canvas = sample();
    return frameDelta >= 2 || (canvas.changedPixels >= 3 && canvas.coloredPixels >= 10);
  }, 'No advancing video frames in the mapped range', 1500);
  if (video.error) throw failure('media', video.error.message || 'Playback error');
  const endTime = video.currentTime;
  check(endTime < 2, 'Playback ended outside the negatively shifted range');
  return { discarded, firstMapped, negative, positive, buffered, startTime, endTime, frameDelta, canvas };
};
runSuite(""" + json.dumps([CASE]) + ", " + json.dumps(files) + ");\n</script>"


def run(args, report):
    if os.name != "nt":
        raise OSError("The timestamp offset fixture requires a Windows host")
    if not args.exe.is_file():
        raise FileNotFoundError(f"Host executable was not found: {args.exe}")
    with TemporaryDirectory(prefix="webrust2-mse-offset-") as tmp:
        directory = Path(tmp)
        files = generate(directory, args.ffmpeg, tracks={"video"})
        media = {path.name: path.read_bytes() for path in directory.iterdir()}

    queue = Queue(maxsize=32)
    with serve(test_page(files), media, queue) as url:
        with (args.host_log.open("xb") if args.host_log else TemporaryFile()) as log:
            with launch(args.exe, url, log, isolated_desktop=True) as process:
                return collect(process, queue, report, args.timeout)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", required=True, type=Path, help="WebRust2 MSE host executable")
    parser.add_argument("--ffmpeg", default="ffmpeg", help="FFmpeg executable with libx264")
    parser.add_argument("--timeout", type=float, default=8, help="Host timeout in seconds")
    parser.add_argument("--json", type=Path, help="Also save the result to this file")
    parser.add_argument("--host-log", type=Path, help="New local file for host stdout/stderr")
    args = parser.parse_args()
    if not math.isfinite(args.timeout) or args.timeout <= 0:
        parser.error("--timeout must be finite and positive")

    start = monotonic()
    report = {"cases": [CASE], "events": []}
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
