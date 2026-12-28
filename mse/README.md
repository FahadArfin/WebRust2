# WebRust2 Servo MediaSource

Experimental native Rust window using Servo 0.9.0 plus the source changes in [servo-mse.patch](servo-mse.patch). Use public test content only. This build lacks a security sandbox for the native host. It never launches another browser. The page sees the real URL. Do not enter credentials or open private links.

The patch connects MediaSource object URLs, SourceBuffer updates, and HTMLMediaElement to the GStreamer MSE library on Windows. It keeps D3D11 decoders eligible for compatible streams, alongside software decoders. The final Servo compositor uses OpenGL. Raw BGRA frames still cross CPU memory. Their original mapped sample is released after the owned pixel copy. Texture-backed frames retain their source.

## Play a public stream

Use the [Windows installation instructions](package/INSTALL.md). Run these commands from the installed folder. The provider handles ads, consent and playback quality. Click Play when required. The host does not sign you in or share an Astra profile.

~~~powershell
./webrust2-mse.exe --lightweight 'https://www.youtube.com/watch?v=8aGhZQkoFbQ'
./webrust2-mse.exe --lightweight 'https://www.twitch.tv/crittervision'
~~~

YouTube receives the [desktop app identity](https://developers.google.com/youtube/terms/required-minimum-functionality) only on the official initial embed request. Twitch receives its [player iframe](https://dev.twitch.tv/docs/embed/video-and-clips/) inside an ephemeral loopback document. A bounded local listener serves this one document on 127.0.0.1 and closes with the host. Only validated YouTube video and Twitch channel or recording URLs enter lightweight mode. Without that switch, the standalone host opens the public page directly.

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
cargo +1.101.0 build --locked
./runtime.ps1 -Sdk D:\wr-sdk -MseLibrary D:\wr-gst-mse\gstmse-1.0-0.dll -PlayLibrary D:\wr-gst-play\gstplay-1.0-0.dll -Destination D:\wr-app
Copy-Item ./target/debug/webrust2-mse.exe D:\wr-app/
D:\wr-app\webrust2-mse.exe https://example.org/
~~~

prepare.ps1 clones the pinned Servo revision and stages the patch. Keep the checkout intact between builds. For later builds, activate the SDK using ./sdk/activate.ps1 -Destination D:\wr-sdk and run Cargo again. Stage the private runtime once per fresh app directory. Use the same toolchain as your installed MSVC headers require. See the [Windows build](../.github/workflows/mse.yml), [SDK notes](sdk/README.md) and [source and licensing notes](THIRD_PARTY.md).

## Measurements

Run the [local playback harness](tests/README.md) with Python and FFmpeg. It generates synthetic media without using a streaming account. Opt in to bounded media diagnostics with the following command. Use a new report path and keep the report private.

~~~powershell
D:\wr-app\webrust2-mse.exe --probe --lightweight --muted --report "$env:TEMP\servo-$([guid]::NewGuid()).jsonl" 'https://www.twitch.tv/crittervision'
~~~

The probe samples the main player for up to 15 seconds. In Twitch lightweight mode it accepts typed measurements from the expected official player window, origin and media ID. Its muted check can use the Twitch Play button. It cannot prove exact content identity or identify every ad. VideoPlaybackQuality counts frames reported by the video sink and can miss drops elsewhere. Independent native counters count buffers on the output pads of D3D11 decoders and the optional converter across the host. Confirm continued increases alongside playback time and frame progress.

Adding --memory to a probe requests one Servo memory report. It returns a fixed set of byte categories and a count of reporting JavaScript runtimes. This measurement can affect timing. Categories can overlap or include nonresident storage and only cover part of process memory. Do not sum them as a working set.

Set WEBRUST2_D3D11_CONVERT to 1 for an experimental GPU color conversion path with software negotiation fallback. Video still returns through a CPU-accessible staging texture before OpenGL presentation. Conversion can increase system memory on some adapters. D3D11 hardware decoding remains eligible with this option off.

## Limits

This initial API targets Window object URLs within one script thread. It lacks worker handles and direct srcObject attachment. Track activation uses the first successful nonempty append. The backend bounds each player's input and supports up to four buffers. The native backend requires the [patched GStreamer 1.26.11 library](gst/README.md) to remove buffered samples. Changing an active buffer’s type and negative timestamp offsets remain limited. A successful API capability check does not establish that a provider's full script, codecs, or session requirements work. No license or authentication bypass is included.
