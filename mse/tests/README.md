# Local MediaSource checks

From WebRust2, supply a built host that accepts the page URL as its first argument. Use Python 3.12 and an FFmpeg build with lavfi, libx264 and AAC. Set `--ffmpeg` if the executable is outside PATH.

```powershell
python mse/tests/smoke.py --exe .\mse\target\release\webrust2-mse.exe --require-frames --isolated-desktop
python mse/tests/smoke.py --exe .\mse\target\release\webrust2-mse.exe --case all --timeout 15 --require-frames
```

The default smoke suite plays a 3.5-second fragmented H.264/AAC fixture and checks the MediaSource lifecycle on a new video element. The full MP4 suite adds invalid operations, recovery, and separate audio and video buffers. To isolate a case, use `--case muxed`, `--case lifecycle`, `--case negative`, or `--case multi`. `--case webm` runs a separate VP8/Opus fixture and requires libvpx and libopus.

The runner generates temporary test patterns and tones, starts a loopback HTTP server on a random port and collects page reports. The default host deadline is eight seconds after launch. The Windows launcher uses a private job that terminates the process tree at the end. The optional isolated desktop requires Windows 10 or newer. Omit the desktop flag for a visible window or a POSIX host.

The JSON report records event checks, buffered intervals, dimensions and media clock progress. `--require-frames` additionally requires changing colored canvas samples or multiple video frame callbacks. A clock-only result cannot establish visible video. These checks do not measure audible audio, identify the GPU backend, or exercise live websites.

Exit codes are 0 for successful requested checks, 1 for a failed or incomplete host run and 2 for setup errors. Use `--json PATH` to save the report. `--host-log PATH` preserves stdout and stderr in a new file. Keep logs local.
