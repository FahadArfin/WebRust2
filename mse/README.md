# WebRust2 Servo MediaSource

Experimental native Rust window using Servo 0.9.0 plus the source changes in [servo-mse.patch](servo-mse.patch). Use public test content only. This build lacks a security sandbox for the native host. It never launches another browser. The page sees the real URL. Do not enter credentials or open private links.

The patch connects MediaSource object URLs, SourceBuffer updates, and HTMLMediaElement to the GStreamer MSE library on Windows. It keeps D3D11 decoders eligible for compatible streams, alongside software decoders. The Windows CI build runs Servo's GLES compositor over ANGLE and D3D11. Focused playback can keep decoded frames in GPU memory through D3D11 conversion and GPU texture sharing. The regular Cargo build retains the WGL implementation for comparisons. A canvas pixel request or unsupported configuration can still require CPU access.

## Play a public stream

Use the [Windows installation instructions](package/INSTALL.md). Run these commands from the installed folder. The provider handles ads, consent and playback quality. Click Play when required. The host does not sign you in or share an Astra profile.

~~~powershell
./webrust2-mse.exe --lightweight 'https://www.youtube.com/watch?v=8aGhZQkoFbQ'
./webrust2-mse.exe --lightweight 'https://www.twitch.tv/crittervision'
~~~

YouTube receives the [desktop app identity](https://developers.google.com/youtube/terms/required-minimum-functionality) only on the official initial embed request. Twitch receives its [player iframe](https://dev.twitch.tv/docs/embed/video-and-clips/) inside an ephemeral loopback document. A bounded local listener serves this one document on 127.0.0.1 and closes with the host. Only validated YouTube video and Twitch channel or recording URLs enter lightweight mode. Without that switch, the standalone host opens the public page directly.

### Native video timing report in 0.1.14

Set `WEBRUST2_D3D11_VIDEO_TIMING=1` in the Windows player process and run the [playback probe](#measurements). The start record reports `videoTiming`. Each successful sample with timing enabled drains a process-wide `nativeVideoTiming` object. The intervals follow successful samples and can vary in length. The sink keeps its last observation across an interval boundary to measure the next gap.

| Fields | What they measure |
| --- | --- |
| `sinkSamples`, `wallGapPairs`, `wallGapTotalUs`, `wallGapMaxUs` | D3D11 samples pulled from the media sink and elapsed monotonic time between consecutive arrivals without a timestamp discontinuity. |
| `ptsGapPairs`, `ptsGapTotalUs`, `ptsGapMaxUs`, `ptsDiscontinuities` | Positive differences in segment running-time presentation timestamps and discontinuities flagged by GStreamer or detected when timestamps regress. Equal or missing timestamps can still contribute to the wall-time gaps. |
| `bunchedPairs` | Valid PTS pairs whose arrival gap is less than half their timestamp gap. |
| `publications`, `replacedBeforeAcquire` | Texture generations published and replaced before a successful first acquisition. A replacement can count while a lock is in flight. |
| `firstLockAttempts`, `firstLockFailures`, `firstLockSuccesses` | WebRender lock outcomes for timed generations awaiting first acquisition. A failed lock can be retried. |
| `publishToLockTotalUs`, `publishToLockMaxUs`, `lockTotalUs`, `lockMaxUs` | Time from publication to the lock attempt and time spent in the lock. Divide totals by `firstLockAttempts` for averages. |

Timing is off by default and leaves repaint scheduling and texture storage unchanged. It records aggregate timings and counts. Compare matched advancing playback windows, with the same provider, rendition, and graphics settings, alongside private working set, commit, and GPU usage. These measurements help locate delays along the delivery path. Physical presentation and the amount of system RAM saved require separate measurements.

### Native video paint timing in 0.1.13

For a comparison with the 0.1.12 experiment, set both `WEBRUST2_D3D11_VIDEO_REPAINT=1` and `WEBRUST2_D3D11_VIDEO_PAINT_CADENCE=1` for the standalone player process. The probe reports `videoRepaint` and `videoPaintCadence`. Both options default to off.

A scheduled paint can pick up a newer texture before another scene is needed. The second switch lets the current paint finish before deciding whether to request a follow-up. A successful paint that acquires the latest image can retire a single pending video refresh. Multiple pending video slots and ambiguous results keep the follow-up. No extra decoded images are queued.

### Native video scheduling experiment in 0.1.12

Set `WEBRUST2_D3D11_VIDEO_REPAINT=1` for a comparison run on Windows. By default the player retains its original repaint path. When enabled, a visible video updating a stable D3D11 texture may request a WebRender frame directly. Updates coalesce while a frame is outstanding. New image keys, dimension changes and software frames retain their normal layout path. The experiment adds no polling or queue of decoded frames.

The probe reports `videoRepaint` as a configuration flag. Compare `published`, `acquired`, `repeated` and `hostPaints` over the same advancing interval. A sink can report no drops while a later stage skips frames. Acquisition alone cannot establish physical presentation.

### Media memory and rendering in 0.1.11

In compact mode, the initial buffer estimate for a compressed response is capped at 512 KiB, or the configured smaller limit. A response can still grow as its decoded bytes arrive. HTTP headers, integrity checks and the maximum accepted payload are unchanged.

The optional diagnostic stream separates four cumulative process counters in `nativeFrames`. The first three cover native video textures and the last covers all host paints.

| Field | What it counts |
| --- | --- |
| `published` | Frame generations submitted to native image slots |
| `acquired` | Generations successfully acquired by WebRender for the first time |
| `repeated` | Further acquisitions of a generation already seen |
| `hostPaints` | Completed window paints, including interface updates and redraws |

A decoder can run ahead of the compositor. A redraw can reuse a video frame. Differences across a short interval can include work queued at either boundary. Neither these counters nor the media sink's dropped-frame count establishes the physical display rate.

### Media memory and diagnostics in 0.1.10

A full HTTP response now retires matching cached partial responses. The network reader waits when all media queue credits are in use. Progressive video can send data directly to a ready decoder and release drained queue storage. Dedicated workers release their startup message buffers after dispatch or shutdown.

For diagnostic runs, a visible player overlay can set `blockedReason` to `ad`, `consent`, `error`, `gate` or `dialog`. These labels describe matched controls. They do not confirm what content a player delivered. The probe records no message text and takes no action on the overlay.

### Compact JavaScript experiments

Version 0.1.9 accepts one optional `--compact-gc` setting before the URL with `--lightweight`. The `malloc` setting reduces the initial allocation threshold from 12 to 8 MiB. The `nursery` setting reduces the young generation limit from 4 to 2 MiB. The `growth` setting reduces low-frequency heap growth from 150% to 130%. They can increase collection time or CPU usage. None of the three changes is enabled by default. When a playback report is requested, its start record includes the selected mode as `compactGc`.

Keep the player, rendition, startup collection, cache and graphics settings fixed when comparing runs. Compare steady private resident memory, commit, CPU, playback progress and frame drops. Report dedicated GPU usage separately. Memory diagnostics can also count fully active and inactive documents without recording URLs.

### AppContainer launch from Astra

Astra builds that expose `--webrust2-mse-sandboxed` can launch their matching pinned MSE executable and private runtime in a disposable Windows AppContainer. Run `astra.exe --webrust2-mse-sandboxed` with a public HTTPS URL. Direct YouTube video links use the lightweight player. Twitch uses its public page because the lightweight wrapper requires a loopback connection. The command is an Astra option and uses the same GStreamer and D3D11 code as the standalone build. Windows policy, graphics drivers, audio and site behavior determine playback compatibility.

## Build

Use an x64 Visual Studio Developer PowerShell on Windows with MSVC build tools, Rust 1.101.0, LLVM with libclang, Python 3, Git and PowerShell 7.3 or newer. Choose a short path. Run in the mse directory.

~~~powershell
./prepare.ps1
./sdk/stage.ps1 -Destination D:\wr-sdk
$env:PATH = "C:\Program Files\LLVM\bin;$env:PATH"
$env:LIBCLANG_PATH = "C:\Program Files\LLVM\bin"
./gst/prepare.ps1 -Destination D:\wr-gst-source
./gst/build.ps1 -Sdk D:\wr-sdk -Source D:\wr-gst-source -Output D:\wr-gst-mse
./gst/play/prepare.ps1 -Destination D:\wr-gst-play-source
./gst/play/build.ps1 -Sdk D:\wr-sdk -Source D:\wr-gst-play-source -Output D:\wr-gst-play
$env:CARGO_BUILD_JOBS = "2"
$env:ZLIB_NO_VCPKG = "1"
$env:WEBRUST2_SEGMENT_HEAP = "1"
$build = @(cargo +1.101.0 build --locked --features angle --message-format=json-render-diagnostics |
    ForEach-Object { if ($_ -match '"reason":"build-script-executed"') { $_ | ConvertFrom-Json } })
if ($LASTEXITCODE) { throw 'Build failed.' }
$angle = @($build | Where-Object package_id -CEQ 'registry+https://github.com/rust-lang/crates.io-index#mozangle@0.7.1')
if ($angle.Count -ne 1) { throw 'Cannot locate the matching ANGLE build.' }
./runtime.ps1 -Sdk D:\wr-sdk -MseLibrary D:\wr-gst-mse\gstmse-1.0-0.dll -PlayLibrary D:\wr-gst-play\gstplay-1.0-0.dll -Destination D:\wr-app
Copy-Item ./target/debug/webrust2-mse.exe D:\wr-app/
foreach ($dll in 'libEGL.dll', 'libGLESv2.dll') {
    Copy-Item -LiteralPath (Join-Path $angle[0].out_dir $dll) -Destination D:\wr-app/
}
D:\wr-app\webrust2-mse.exe https://example.org/
~~~

prepare.ps1 clones the pinned Servo revision and stages the patch. Keep the checkout intact between builds. For later builds, activate the SDK using ./sdk/activate.ps1 -Destination D:\wr-sdk and run Cargo again. Stage the private runtime once per fresh app directory. Use the same toolchain as your installed MSVC headers require. See the [Windows build](../.github/workflows/mse.yml), [SDK notes](sdk/README.md) and [source and licensing notes](THIRD_PARTY.md).

## Measurements

Run the [local playback harness](tests/README.md) with Python and FFmpeg. It generates synthetic media without using a streaming account. Opt in to bounded media diagnostics with the following command. Use a new report path and keep the report private.

~~~powershell
D:\wr-app\webrust2-mse.exe --probe --lightweight --muted --report "$env:TEMP\servo-$([guid]::NewGuid()).jsonl" 'https://www.twitch.tv/crittervision'
~~~

The probe samples the main player for up to 15 seconds, or 21 seconds for the focused Twitch player to allow its initial quality switch. In Twitch lightweight mode it accepts typed measurements from the expected official player window, origin and media ID. Its muted check can use the Twitch Play button. It cannot prove exact content identity or identify every ad. VideoPlaybackQuality counts frames reported by the video sink and can miss drops elsewhere. Independent native counters count buffers on the output pads of D3D11 decoders and the optional converter across the host. Confirm continued increases alongside playback time and frame progress.

Adding `--memory` to a probe requests one Servo memory report. It returns byte categories and anonymous counts for each type of reporting JavaScript runtime, including nursery capacity and garbage collection counts. Up to 64 runtime details are recorded. This measurement can affect timing. On recent Windows versions the probe also requests a [default process heap summary](https://learn.microsoft.com/en-us/windows/win32/api/heapapi/nf-heapapi-heapsummary). Categories can overlap or include nonresident storage and only cover part of process memory. Do not sum them as a working set.

The probe's `appendMemory` field reports current and peak Rust allocation capacity held by GStreamer for MediaSource appends in the whole process. Shared slices keep the originating allocation charged until the last reference is released. These counters exclude the JavaScript source bytes, GStreamer's own copies, decoder surfaces and allocator overhead.

## Check the player while watching

Press **F8** in the Windows MSE window to show process memory in the title bar. Press it again to turn sampling off. The display refreshes every two seconds while visible. Minimizing suspends the monitor. It reads Windows process and GPU counters locally, without injecting a page script. Values are for this player process only. Desktop composition, the video driver and a separate Astra window can have additional allocations.

Private RAM is resident memory private to the process. Commit includes private allocations that may be paged out. Dedicated GPU memory and shared GPU memory are separate counters. An unavailable reading is left unknown. These numbers can overlap and should not be added.

## Graphics and memory settings

The focused player requests D3D11 decode and color conversion. With the `angle` feature and D3D11 interop enabled, set `WEBRUST2_ANGLE_CONVERTER_SHARE=1` to test BGRA output directly into a shareable converter pool texture. The default uses the owned-copy bridge. ANGLE samples that same allocation through an EGL pbuffer while holding a keyed mutex with bounded waits. A frame backed by a regular texture can use the producer's shared-copy bridge. ANGLE can also copy a shared texture into a local EGLImage when direct sampling is unavailable. The owned-copy paths can reuse up to three idle presentation textures and avoid bridge copies for redraws of the same generation. On the experimental path, each idle entry can retain up to four detached EGL registrations for the same texture identities in the same context. The GstBuffer returns to its pool after unlock. Explicit pixel reads and sampling use a per-allocation reservation to prevent concurrent access to a keyed resource. WGL builds use WGL interop on compatible drivers. Software paths remain available. On Windows the single-process player uses process-local IPC. This avoids creating global named pipes in an AppContainer. Normal navigation, close and playback still need runtime verification for each distribution.

With compact media caching, the HTTP decoder budgets 512 KiB per eligible media response while passing chunks to the fetch dispatcher. An oversized chunk can occupy the full budget by itself and one additional read can be pending. The script task queue, decoder surfaces and total process memory are outside this budget.

The standalone host accepts `--compact-gc malloc` with `--lightweight` to try an 8 MiB JavaScript malloc GC base. The focused default is 12 MiB. `--compact-gc nursery` independently tries a 2 MiB nursery maximum per JavaScript runtime, down from 4 MiB. `--compact-gc growth` independently tries a 130% low-frequency heap growth factor, down from the effective 150%. Each flag value changes one setting. The flags require compact JavaScript. Set `WEBRUST2_STARTUP_GC=0` in both arms to isolate the experiment from startup shrinking GC. Use matching playback and measure private working set, CPU, collection counts and frame delivery before drawing conclusions.

For a controlled comparison, set these variables in the standalone host’s environment.

| Setting | Effect |
| --- | --- |
| `WEBRUST2_D3D11_INTEROP=1` | Request GPU presentation on general pages. This is the default for `--lightweight`. |
| `WEBRUST2_D3D11_INTEROP=0` | Disable interop while keeping hardware decode eligible. Add `WEBRUST2_D3D11_CONVERT=1` for GPU color conversion followed by CPU staging. |
| `WEBRUST2_ALL_PLUGINS=1` | Scan the full private plugin directory. The focused path first tries 38 playback plugins and checks that the necessary decoders and parsers loaded. |
| `WEBRUST2_DISCARD_HISTORY=1` | Diagnostic runtime control. Release inactive session-history documents in MSE windows. Navigating back or forward to those entries reloads them. The focused YouTube player already uses this history policy. |
| `WEBRUST2_TAB_POOL` | Experimental shared public X tabs only. Painters using one ANGLE context share shader programs. Hidden GPU buffers release their backing textures after 500 ms. WEBRUST2_NONINTERACTIVE and WEBRUST2_VERIFY_SLOTS are for disposable headless checks only. The latter adds synthetic per-tab test markers. Use script for top-level event loop reuse, gpu for one ANGLE output with independent offscreen buffers, or both. Unset keeps separate contexts and loops. |
| `WEBRUST2_TAB_MEMORY` | In a shared 0.1.22 host, hidden painters clear disposable WebRender caches after 450 ms and use smaller tiles and texture atlases. The page and viewport remain alive. For comparison, `baseline` selects the previous policy. `balanced` retains baseline JIT and applies hidden-view paint suppression, a 2 MiB nursery, staggered startup GC and a single default-heap optimization. The lean option uses the baseline interpreter for JS while preserving the WebAssembly compiler. |
| `WEBRUST2_TAB_REPORT=1` | Shared host diagnostics only. Request one aggregate memory report after 16 seconds and expose selected anonymous counters on the first window. No URLs or page text are exported. |
| `WEBRUST2_TAB_PIPE` | Astra-only inherited read handle in 0.1.16. One disposable host can open up to eight HTTPS x.com views under one Servo instance. Each view has a dedicated window, surface and input state. The process, cookies, storage and crash boundary are shared. Never mix users or profiles. Use isolated launches for sensitive work. The network layer checks document navigation including redirects. |
| `WEBRUST2_COMPACT_JS=1` | In 0.1.15, allow ordinary full-page tabs to opt into baseline JS and WebAssembly compilers, a 4 MiB nursery limit, earlier collection and one layout worker. This preserves the original URL and does not select a video embed. Full pages keep their usual compilers when unset. Measure CPU alongside memory. |
| `WEBRUST2_COMPACT_JS=0` | Restore optimizing JavaScript, WebAssembly and regular expression compilers and the previous collection thresholds for focused players. The compact default uses the baseline compilers and can increase CPU use. |
| `WEBRUST2_COMPACT_CACHE=0` | Restore normal cache admission. By default the focused player admits only completed bodies to its memory cache, with a 32 MiB body budget divided among the cache slots. At 64 slots a URL and its variants share 512 KiB. Requests over that limit can use more bandwidth on replay. Active transfers, external readers and cache metadata are outside this limit. |
| `WEBRUST2_COMPACT_MEDIA_CACHE=0` | Allow eligible encoded audio and video replays to use the ordinary 512 KiB compact cache. By default the focused player streams eligible cacheable MP4, WebM and MPEG-TS fetch/XHR responses without a replay copy, including byte ranges. Repeat requests can use more bandwidth. The probe reports `skippedMediaReplays` and `skippedMediaReplayBytes` as completed transfers and traffic. |
| `WEBRUST2_MSE_APPEND_MEMORY_MIB=64` | Opt in to a process-wide limit on Rust append capacity held by GStreamer. Values from 1 to 256 MiB are accepted. A full budget rejects an append with `QuotaExceededError` before submitting it to the parser. The player can retry after capacity is released. |
| `WEBRUST2_STREAM_UNCACHED=0` | Keep a duplicate network response for comparison. By default eligible uncached script requests stream as chunks. With the compact cache enabled, eligible cacheable script requests retain replay bytes up to the per-URL cap. On crossing the cap, they discard the replay buffer and continue delivering chunks. Integrity-checked and preloaded responses keep their full-buffer handling. Probe counts measure transfers and traffic volume. |
| `WEBRUST2_ANGLE_DIRECT=0` | Force the producer and ANGLE-local copies in Windows ANGLE builds. |
| `WEBRUST2_ANGLE_CONVERTER_SHARE=1` | Enable experimental shareable converter output. By default the owned-copy bridge keeps the producer copy and skips the local copy where direct ANGLE sampling works. |
| `WEBRUST2_WGL_DIRECT=1` | Opt in to sampling the converter’s original BGRA texture on a WGL host with D3D11 interop. Exact-size, single-level textures can skip the producer copy. Other frames use the existing copied or software path. |
| `WEBRUST2_OPTIMIZE_HEAP=1` | Windows focused playback experiment. Requires `WEBRUST2_STARTUP_GC=1`. After eight seconds of playback progress and a quiet period after collection, request resource optimization on the process default Windows heap once. The `heapOptimization` event reports API status, duration and committed heap bytes where available. Other heaps, private working set, GPU allocations and the amount returned to Windows can differ. |
| `WEBRUST2_STARTUP_GC=1` | Diagnostic only, off by default. Compact focused playback can request one blocking shrinking collection per active window or dedicated worker runtime after video starts. A collection may pause scripts or affect frame delivery. The memory probe reports counts and elapsed microseconds. |
| `WEBRUST2_MSE_BACK_SECONDS=6` | Focused default. Trim played groups on new appends during steady playback. A seek to older material may require the site to fetch it again. Set 0 for quota-only eviction. |
| `WEBRUST2_SEGMENT_HEAP=1` | Build-time option used by Windows CI. Embeds the Windows [segment heap manifest](https://learn.microsoft.com/en-us/windows/win32/sbscs/application-manifests#heaptype). |

Focused players use one layout worker. In compact mode the maximum nursery is 4 MiB per JavaScript runtime, with earlier garbage collection under allocation pressure. With compact mode disabled the maximum nursery is 12 MiB. These settings leave the tenured heap and WebAssembly memory uncapped. Only explicit GPU counters and advancing frames can confirm the path for a given stream. Video-surface readbacks count transfers performed by the native presentation bridge. They do not measure all driver activity. Dedicated VRAM is reported separately from system RAM.

On ANGLE, `angleConverterTextureUnlocks` counts successful releases after direct sampling of a converter allocation. It is a subset of `angleDirectUnlocks`. Verify it alongside advancing video and `producerCopies`, `angleLocalCopies`, `angleDirectFallbacks` and `surfaceReadbacks`. GPU color conversion still runs between decoder output and the sampled BGRA texture. Display composition, driver-internal transfers and overlay use are outside these counters.

On WGL, the copied path reuses the texture for redraws of the same frame. The direct path retains each converter buffer through release of the WGL registration. Run `mse/tests/presentation.py --exe <WGL host> --wgl-direct` for the direct path or use `--wgl-redraw` for the copied path. `producerCopies` counts explicit D3D11 bridge copies, `wglDirectImports` counts direct WGL imports, and `sameFrameHits` counts reuse without a new producer copy. Color conversion and display composition occur outside these bridge counters.

## Limits

This initial API targets Window object URLs within one script thread. It lacks worker handles and direct srcObject attachment. Track activation uses the first successful nonempty append. The backend bounds each player's input and supports up to four buffers. The native backend requires the [patched GStreamer 1.26.11 library](gst/README.md) to remove buffered samples. Segment mode supports signed timestamp offsets. Sequence mode requires nonnegative offsets. Changing the type of an active buffer is unsupported. AV1 Main in MP4 and WebM requires an appropriate parser and decoder. An accepted 10-bit video format does not imply HDR output. A successful API capability check does not establish that a provider's full script, codecs, or session requirements work. No license or authentication bypass is included.
