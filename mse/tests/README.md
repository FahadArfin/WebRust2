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
| `all` | All MP4 cases (`muxed`, `lifecycle`, `negative`, `multi`), including invalid operations, recovery, and separate audio and video buffers | libx264, AAC |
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

## Response memory and correctness

Run both modes against the same installed Windows host. Each check uses an isolated desktop and an ephemeral HTTP server bound to loopback. It checks repeated XHR ArrayBuffer access, detachment, reuse and an empty HEAD response. It compares every byte of a 393,239-byte uncached response, verifies cache replay without a second origin fetch and checks acceptance and rejection of integrity metadata. Only the uncached response should count toward the streaming counter when enabled.

~~~powershell
python mse/tests/response_buffers.py --exe $exe --stream-uncached 0
python mse/tests/response_buffers.py --exe $exe --stream-uncached 1
~~~

The counter measures traffic that avoided a redundant response body. The fixture does not estimate resident RAM savings.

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
