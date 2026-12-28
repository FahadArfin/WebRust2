# Local MediaSource checks

From WebRust2, supply a built host that accepts the page URL as its first argument. Use Python 3.12 and an FFmpeg build with lavfi and the encoders for the requested cases. Set `--ffmpeg` if the executable is outside PATH.

```powershell
python mse/tests/smoke.py --exe .\mse\target\release\webrust2-mse.exe --require-frames --isolated-desktop
python mse/tests/smoke.py --exe .\mse\target\release\webrust2-mse.exe --case all --timeout 15 --require-frames
python mse/tests/smoke.py --exe .\mse\target\release\webrust2-mse.exe --case webm --require-frames --isolated-desktop
python mse/tests/smoke.py --exe .\mse\target\release\webrust2-mse.exe --case vp9 --require-frames --isolated-desktop
python mse/tests/typed.py --exe .\mse\target\release\webrust2-mse.exe --json typed.json
```

| Case | Coverage | FFmpeg encoders |
| --- | --- | --- |
| `smoke` (default) | Fragmented H.264/AAC playback and the MediaSource lifecycle | libx264, AAC |
| `all` | Short MP4 suite (`muxed`, `lifecycle`, `negative`, `multi`), including invalid operations, recovery, and separate audio and video buffers | libx264, AAC |
| `webm` | Segmented VP8/Opus playback | libvpx, libopus |
| `vp9` | Segmented VP9 profile 0/Opus playback using `vp09.00.10.08` | libvpx-vp9, libopus |

The separate typed-source test checks direct HTML video with VP9 and AV1 in WebM. It compares full codec declarations, verifies rejection of malformed values, then measures playback time and moving frames from both files. It uses a local server and a private Windows desktop.

The WebM cases append an initialization segment and individual clusters for a 160×90, 3.5-second moving pattern with an Opus tone. They check for a nearly full continuous range before ending the stream so a regression that fragments the timeline between consecutive Opus packets fails before playback.

The runner generates temporary test patterns and tones, starts a loopback HTTP server on a random port and collects page reports. The default host deadline is eight seconds after launch. The Windows launcher uses a private job that terminates the process tree at the end. The optional isolated desktop requires Windows 10 or newer. Omit the desktop flag for a visible window or a POSIX host.

The JSON report records event checks, buffered intervals, dimensions and media clock progress. `--require-frames` additionally requires changing colored canvas samples or multiple video frame callbacks. A clock-only result cannot establish visible video. These checks do not measure audible audio, identify the GPU backend, or exercise live websites.

Exit codes are 0 for successful requested checks, 1 for a failed or incomplete host run and 2 for setup errors. Use `--json PATH` to save the report. `--host-log PATH` preserves stdout and stderr in a new file. Keep logs local.

## MediaSource sample ownership

On Windows open an x64 Visual Studio Developer PowerShell with LLVM and FFmpeg on PATH. Point the following command to the staged GStreamer SDK and a matching rebuilt DLL. Choose a fresh absolute output directory.

~~~powershell
./mse/tests/check-mse-sample-ownership.ps1 -Sdk $sdk -MseDll $dll -Output $output
~~~

This check generates synthetic fragmented MP4, runs it through msesrc, counts samples delivered to a sink, requires end of stream and checks the GStreamer leaks tracer after teardown. Use -ExpectLeaks only on a known affected comparison build. The synthetic check measures retained sample objects. Live private working set needs separate measurement.

## MediaSource back buffer

```powershell
python mse/tests/smoke.py --exe $exe --case back-buffer --require-frames --isolated-desktop
python mse/tests/smoke.py --exe $exe --case back-buffer-control --require-frames --isolated-desktop
```

Each case plays a 14-second local H.264 fixture below the native byte quota. During steady playback, two appends must extend the continuous buffered interval and preserve the playhead. The six-second window case requires both appends to evict complete played groups. The zero-window control must keep the original buffered start. Both cases play beyond the previous buffered end. Each host has a 25-second default deadline. The reported intervals measure MediaSource retention in WebRust2.

## Response memory and correctness

Run both modes against the same installed Windows host. Each check uses an isolated desktop and an ephemeral HTTP server bound to loopback. It checks repeated XHR ArrayBuffer access, detachment, reuse and an empty HEAD response. It compares every byte of a 393,239-byte uncached response, verifies cache replay without a second origin fetch and checks acceptance and rejection of integrity metadata. Only the uncached response should count toward the streaming counter when enabled.

~~~powershell
python mse/tests/response_buffers.py --exe $exe --stream-uncached 0
python mse/tests/response_buffers.py --exe $exe --stream-uncached 1
~~~

The counter measures traffic that avoided a redundant response body. The fixture does not estimate resident RAM savings.

A gzip-compressed classic script exercises the native loader with a wire length above 105 KiB and a decoded length above 512 KiB. The wire length would produce a hint above 512 KiB under the five-times estimate. The harness checks that a wrong integrity digest prevents execution and that the exact decoded script executes through its final statement beyond the compact hint.

## GPU presentation and timing

These short Windows checks run on a private desktop. Point `$exe` to the installed or staged MSE executable. FFmpeg needs libx264 and libaom-av1. The presentation tests read a small set of backbuffer pixels from a synthetic loopback document, check their layout and motion and require increasing decoder and interop counters. They report a failure or missing evidence if the driver lacks the requested hardware path.

~~~powershell
python mse/tests/presentation.py --exe $exe
python mse/tests/presentation.py --exe $exe --cpu
python mse/tests/adaptation.py --exe $exe
python mse/tests/av1.py --exe $exe
python mse/tests/av1.py --exe $exe --ten-bit
python mse/tests/av1.py --exe $exe --webm
python mse/tests/av1.py --exe $exe --webm --ten-bit
python mse/tests/offset.py --exe $exe
~~~

The CPU control disables the GPU presentation bridge while keeping hardware decoding eligible. Adaptation checks a resolution change on a single video element. The offset test drops a pre-zero keyframe group, measures the remapped media ranges and verifies playback after the offset changes sign. Live player requirements and driver memory can differ from these local checks.

### Cached response sizes and D3D11 upload

Run the response test with the defaults, `--compact-media-cache 0`,
`--compact-cache 0`, and `--stream-uncached 0`.
All modes verify every byte and require one origin hit across two reads of a
512 KiB body. A body one byte larger must be fetched twice in compact mode and
once in the control. Reloading a fresh URL whose chunked body grows past the
limit must supersede the older bytes. The fixture requires three origin requests
for that URL in compact mode and two in the control. The two large buffered
fetches and two large chunked fetches must all discard their replay copy with
both options enabled. With media replay disabled, each valid MP4 and MPEG-TS
fetch hits the origin twice and the probe counts four skipped replays. Ordinary
compact cache admission hits the origin once per media fixture. The MPEG-TS
fixture checks a 206 response and the audio fixture checks integrity validation.
The counters measure behavior and traffic volume.

Use presentation.py --staging with the ANGLE host to exercise the direct
padded-row upload from the mapped D3D11 staging surface. That control forces
a readback for a muted loopback fixture only. Use the default presentation
case to verify GPU sharing without staging.

```powershell
python mse/tests/presentation.py --exe $exe --angle-converter
python mse/tests/presentation.py --exe $exe --angle-direct
python mse/tests/presentation.py --exe $exe --angle-copy
```

The converter case requires correct moving pixels and advancing hardware decode,
conversion and direct sampling of the converter pool texture. Both bridge copies,
video-surface readbacks and fallbacks must stay at zero. The direct control uses
the owned producer copy and requires advancing direct ANGLE unlocks with zero local
copies. The copied control requires advancing ANGLE-local copies with zero direct
unlocks. The counters cover the bridge and leave color conversion and desktop
compositing outside the scope.
