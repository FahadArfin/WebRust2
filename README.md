# WebRust2

## Native YouTube and Twitch playback on Windows

[WebRust2 MSE](mse/README.md) embeds a patched Servo engine in a Rust window and connects MediaSource to GStreamer for official YouTube and Twitch playback. On supported Windows hardware it can use D3D11 video decoding and ANGLE compositing. The standalone host runs with your Windows permissions. Use public test media and avoid sign-ins or private links. Availability, playback quality and decoder selection depend on the site, stream and driver.

Both packages require x64 PowerShell 7.3 or later for installation. Verify the ZIP against its release checksum before extracting it. Run the installer commands below from the matching extracted package. Click the site's Play button if prompted.

### Astra Browser 0.1.19 integration

Astra 0.1.19 verifies and launches the pinned **WebRust2 MSE 0.1.8** executable and private runtime. The installer creates `WebRust2\mse` in the Astra directory and requires that target to be absent. [Download 0.1.8 and its checksum](https://github.com/FahadArfin/WebRust2/releases/tag/mse-v0.1.8) · [Verification and installation](https://github.com/FahadArfin/WebRust2/blob/mse-v0.1.8/mse/package/INSTALL.md)

~~~powershell
$astra = Read-Host 'Directory containing the Astra 0.1.19 astra.exe'
.\install.ps1 -AstraDirectory $astra
& (Join-Path $astra 'astra.exe') --webrust2-mse 'https://www.youtube.com/watch?v=8aGhZQkoFbQ'
~~~

Short 0.1.8 runs on a Radeon RX 9070 XT recorded advancing YouTube AV1 and Twitch H.264 playback with hardware decode and zero reported drops. ANGLE sampled converted D3D11 textures without copies or CPU readbacks at that handoff. [0.1.8 release measurements](https://github.com/FahadArfin/WebRust2/releases/tag/mse-v0.1.8#short-playback-samples-on-a-radeon-rx-9070-xt)

### Standalone WebRust2 MSE 0.1.9 for Windows x64

The new **0.1.9 prerelease** is a standalone experiment. Install it into a fresh local folder using `-Destination`. [Download 0.1.9 and its checksum](https://github.com/FahadArfin/WebRust2/releases/tag/mse-v0.1.9) · [Verification and installation](https://github.com/FahadArfin/WebRust2/blob/mse-v0.1.9/mse/package/INSTALL.md)

~~~powershell
$app = Join-Path $env:LOCALAPPDATA 'WebRust2-MSE-0.1.9'
.\install.ps1 -Destination $app
& (Join-Path $app 'webrust2-mse.exe') --lightweight 'https://www.youtube.com/watch?v=8aGhZQkoFbQ'
& (Join-Path $app 'webrust2-mse.exe') --lightweight 'https://www.twitch.tv/crittervision'
~~~

Version 0.1.9 releases consumed script buffers earlier and offers [opt-in JavaScript garbage collection settings](mse/README.md#compact-javascript-experiments). A three-second 720p YouTube sample measured 172.0 MiB of private resident RAM and 469.3 MiB of private commit. That sample is too short to establish a RAM saving. The Twitch samples advanced with hardware decode, but a player overlay left playback of the requested stream inconclusive. [0.1.9 release measurements](https://github.com/FahadArfin/WebRust2/releases/tag/mse-v0.1.9)

In either player, press **F8** to toggle memory readings in the title bar. Sampling pauses while the window is minimized. Private resident RAM, private commit, dedicated VRAM and shared GPU memory measure different resources and can overlap.

### Historical WebRust2 MSE 0.1.3 measurements on a Radeon RX 9070 XT

Astra 0.1.17 pins this [Windows package](https://github.com/FahadArfin/WebRust2/actions/runs/52255131820). For Astra 0.1.16, keep the [0.1.1 bundle](https://github.com/FahadArfin/WebRust2/releases/tag/mse-v0.1.1) with the older browser. Use a new folder for each pair.

The 0.1.3 package included the MediaSource sample lifetime fix from 0.1.2. A replay of 42 compressed samples through the old GStreamer plugin left 42 samples live at shutdown. The fixed plugin delivered all 42 with zero left live. The [ownership check](mse/tests/check-mse-sample-ownership.ps1) measures that particular leak.

In the focused player, completed HTTP body allocations are subject to a 32 MiB limit per in-memory cache, including at most 512 KiB per URL. Active responses, JavaScript and media buffers are accounted separately. Set `WEBRUST2_COMPACT_CACHE=0` for the ordinary-cache control when launching the standalone player. The comparisons below used `WEBRUST2_STARTUP_GC=1` for both configurations. This requests a single shrinking collection for each participating JavaScript runtime after playback starts. Collection may briefly pause a script.

| Official player | Ordinary cache | Bounded cache | Private commit, bounded | Dedicated GPU, bounded | Shared GPU, bounded |
|---|---:|---:|---:|---:|---:|
| YouTube 720p AV1 | 176.8 | 176.2 | 480.5 | 277.0 | 6.8 |
| Twitch 1080p H.264, first pair | 262.1 | 308.9 | 590.0 | 255.2 | 13.8 |
| Twitch 1080p H.264, reversed order | 261.8 | 257.3 | 581.1 | 255.2 | 13.8 |

The two cache columns are private resident RAM in MiB. All figures are medians of three one-second playback samples near the end of short runs on Windows 11 with a Radeon RX 9070 XT. Each run used a fresh muted process, compact JavaScript, a one-time startup collection per eligible runtime and no heap diagnostics. Measurements exclude the Astra shell and observer. GPU counters may overlap other counters.

All six runs showed advancing frames, D3D11 hardware decoding, zero reported drops, no detected Chromium process and no video bridge readbacks. The bridge still copies textures on the GPU. The variation between Twitch runs is larger than the effect we can attribute to the cache. The limit bounds what the cache retains and can increase network traffic. It does not establish a lower steady working set.

### Previous measurements from WebRust2 MSE 0.1.1

This release reuses unchanged frames on redraw, frees a redundant response buffer after JavaScript receives an ArrayBuffer and streams eligible uncached requests without retaining a second response body. Use Astra 0.1.16 for browser integration. Older Astra builds pin a different executable.

| Official player | Private RAM | Private commit | Dedicated VRAM | Shared GPU memory | Decoded frames reported by the player |
|---|---:|---:|---:|---:|---:|
| YouTube, 720p AV1 | 207.3 | 513.9 | 277.0 | 6.8 | 320 |
| Twitch, 1080p H.264 | 314.0 | 596.0 | 255.2 | 13.8 | 476 |

The [Windows package](https://github.com/FahadArfin/WebRust2/actions/runs/52245829156) ran both official players with advancing video, hardware decode, zero reported drops, no CPU readbacks by the video bridge and no detected Chromium process. The values are in MiB, using three one-second playback samples per process. The small differences from 0.1.0 went in opposite directions. Live content and startup timing vary, so these runs cannot establish a consistent RAM saving from the new changes.

### How 0.1.0 compared with the WGL compositor

On this Windows 11 system the largest measured change came from switching Servo composition from WGL to ANGLE on D3D11. Both builds already had D3D11 video decoding and a GPU presentation bridge. The release also uses smaller JavaScript nurseries for focused players.

| Official player | Earlier WGL private RAM | Release private RAM | Release private commit | Dedicated VRAM | Shared GPU memory |
|---|---:|---:|---:|---:|---:|
| YouTube, 720p AV1 | 393.7 | 204.1 | 509.0 | 276.2 | 6.8 |
| Twitch, 1080p H.264 | 637.9 | 325.4 | 605.7 | 255.2 | 13.8 |

Values are MiB. Each [earlier build](https://github.com/FahadArfin/WebRust2/actions/runs/52231728218) and [release](https://github.com/FahadArfin/WebRust2/actions/runs/52240802523) ran the links above on an isolated Windows desktop. Each figure is the median of three one-second samples during video playback. The release reported zero dropped frames, zero video-surface readbacks and no detected Chromium process. The bridge still makes copies between GPU textures. The sites chose matching resolutions and codecs, but the live content changed. These short comparisons do not predict long sessions. Memory counters can overlap and should not be added.

### Other hosts

| Windows host | Engine and purpose |
| --- | --- |
| [WebRust2 MSE](mse/README.md) | Experimental patched Servo with MediaSource and D3D11-capable decoders |
| [WebRust2 Gecko](gecko/README.md) | Installed Firefox in a fresh profile for site compatibility |
| [WebRust2 Player](player/README.md) | Standalone WebView2 embed |
| [WebRust2](#servo-test-browser) | Stock Servo test browser |

## WebView2 compatibility player

[Download WebRust2 Player](https://github.com/FahadArfin/WebRust2/releases/tag/player-v0.1.0) or use the same media library in [Astra Browser](https://github.com/FahadArfin/Astra-Browser). The standalone player starts one WebView2 window, requests the D3D11 graphics path and skips the Astra shell and Servo. Microsoft Edge WebView2 Evergreen is required.

~~~powershell
./webrust2-player.exe https://www.twitch.tv/crittervision
~~~

[Playback instructions and measured memory](player/README.md). The stock Servo runtime below lacks the MediaSource changes from WebRust2 MSE.

## Servo test browser

An experimental Windows x64 Servo backend for [Astra Browser](https://github.com/FahadArfin/Astra-Browser). It runs the [official Servo 0.9.0 engine](https://github.com/servo/servo/releases/tag/v0.9.0) in its own window. The small Rust host starts one Servo session with a fresh configuration directory, a two-thread layout setting and a Windows job that closes the engine with the host.

**For public test pages only.** A job controls process lifetime and provides no security sandbox. This experiment has no WebView2 isolation guarantee, extension support, shared logins, or certified DRM support. The URL is visible in process arguments. Avoid private links and sensitive data. Configuration cleanup is best effort after abnormal termination. The address restrictions govern the starting URL only.

### Try Servo

Download WebRust2-win-x64.zip from Releases or the Windows workflow artifact. Extract the WebRust2 folder next to astra.exe. Open PowerShell 7 in the directory containing astra.exe and run

~~~powershell
./WebRust2/scripts/runtime.ps1 -Destination ./WebRust2/servo
./astra.exe --webrust2 https://example.org/
~~~

The setup helper downloads Servo once and verifies the pinned SHA-256 before extraction. Keep the entire folder together. It never replaces an existing runtime. The portable Astra package is convenient for this layout. Astra also offers **Tools → Open in WebRust2**. The menu keeps the current tab open. Launch directly for a clean measurement without a second engine.

For a standalone session, run **WebRust2/webrust2.exe https://example.org/**. The host accepts one HTTPS address or numeric HTTP loopback address. No file, data, or browser flags are passed through. To remove the optional backend, close its windows and remove its WebRust2 folder.

## Direct Rust embedding

The [native developer build](native/README.md) links the Servo crate directly into a small Rust window. The [native workflow](https://github.com/FahadArfin/WebRust2/actions/workflows/native.yml) compiles this path separately. It uses OpenGL, has limited input handling and omits the GStreamer media backend. Astra 0.1.12 through 0.1.14 use the official runtime path above. Do not substitute the developer executable for the pinned host.

## Build and verify

Use Windows x64, the MSVC toolchain, Rust 1.101 and PowerShell 7.

~~~powershell
cargo build --locked --release
./scripts/runtime.ps1 -Destination target/release/servo
python tests/smoke.py --exe target/release/webrust2.exe
~~~

The Windows workflow compiles the host, stages the official runtime and verifies a one-time loopback beacon after Servo executes JavaScript and computes CSS layout. [Runtime provenance and licenses](scripts/THIRD_PARTY.md).

### Streaming readiness

The headless workflow records MediaSource, encrypted media and video frame callback availability along with the runtime's H.264, AV1 and VP9 file format claims. Read the JSON in the layout step of each [Windows run](https://github.com/FahadArfin/WebRust2/actions/workflows/windows.yml). Passing requires a real browser measurement. An unavailable API is a valid measurement. Codec claims alone cannot establish playback or acceleration.

In the [Astra 0.1.12 measurements](https://github.com/FahadArfin/Astra-Browser/blob/v0.1.12/docs/RAM-AND-VIDEO.md), a local H.264 clip progressed while AV1 failed. The historical results used stock Servo. The separate MSE build adds the streaming path described above.

Servo chooses its own rendering and media paths. The stable Astra backend keeps its existing D3D11 path. A lower working set on an incomplete page is not evidence of more efficient video playback. Compare identical content, resolution, frame progress, dropped frames, CPU, private working set, commit and GPU counters before drawing conclusions.
