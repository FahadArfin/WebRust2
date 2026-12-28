# Local MediaSource checks

From WebRust2, supply a built host that accepts the page URL as its first argument. Use Python 3.12 and an FFmpeg build with lavfi and the encoders for the requested cases. Set `--ffmpeg` if the executable is outside PATH.

```powershell
python mse/tests/smoke.py --exe .\mse\target\release\webrust2-mse.exe --require-frames --isolated-desktop
python mse/tests/smoke.py --exe .\mse\target\release\webrust2-mse.exe --case all --timeout 15 --require-frames
python mse/tests/smoke.py --exe .\mse\target\release\webrust2-mse.exe --case webm --require-frames --isolated-desktop
python mse/tests/smoke.py --exe .\mse\target\release\webrust2-mse.exe --case vp9 --require-frames --isolated-desktop
```

| Case | Coverage | FFmpeg encoders |
| --- | --- | --- |
| `smoke` (default) | Fragmented H.264/AAC playback and the MediaSource lifecycle | libx264, AAC |
| `all` | All MP4 cases (`muxed`, `lifecycle`, `negative`, `multi`), including invalid operations, recovery, and separate audio and video buffers | libx264, AAC |
| `webm` | Segmented VP8/Opus playback | libvpx, libopus |
| `vp9` | Segmented VP9 profile 0/Opus playback using `vp09.00.10.08` | libvpx-vp9, libopus |

The WebM cases append an initialization segment and individual clusters for a 160×90, 3.5-second moving pattern with an Opus tone. They check for a nearly full continuous range before ending the stream so a regression that fragments the timeline between consecutive Opus packets fails before playback.

The runner generates temporary test patterns and tones, starts a loopback HTTP server on a random port and collects page reports. The default host deadline is eight seconds after launch. The Windows launcher uses a private job that terminates the process tree at the end. The optional isolated desktop requires Windows 10 or newer. Omit the desktop flag for a visible window or a POSIX host.

The JSON report records event checks, buffered intervals, dimensions and media clock progress. `--require-frames` additionally requires changing colored canvas samples or multiple video frame callbacks. A clock-only result cannot establish visible video. These checks do not measure audible audio, identify the GPU backend, or exercise live websites.

Exit codes are 0 for successful requested checks, 1 for a failed or incomplete host run and 2 for setup errors. Use `--json PATH` to save the report. `--host-log PATH` preserves stdout and stderr in a new file. Keep logs local.
