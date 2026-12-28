# WebRust2 Servo MediaSource

Experimental native Rust window using Servo 0.9.0 plus the source changes in [servo-mse.patch](servo-mse.patch). Use public test content only. This build lacks a security sandbox for the native host. It never launches another browser. The page sees the real URL. Do not enter credentials or open private links.

The patch connects MediaSource object URLs, SourceBuffer updates, and HTMLMediaElement to the GStreamer MSE library on Windows. It keeps D3D11 decoders eligible for compatible streams, alongside software decoders. The final Servo compositor uses OpenGL. Raw BGRA frames still cross CPU memory. Their original mapped sample is released after the owned pixel copy. Texture-backed frames retain their source.

## Build

Use Windows x64, MSVC build tools, Rust 1.101.0, LLVM with libclang, Python 3, Git and PowerShell 7. Choose a short path. Run in the mse directory.

~~~powershell
./prepare.ps1
./sdk/stage.ps1 -Destination D:\wr-sdk
$env:PATH = "C:\Program Files\LLVM\bin;$env:PATH"
$env:LIBCLANG_PATH = "C:\Program Files\LLVM\bin"
$env:CARGO_BUILD_JOBS = "2"
cargo +1.101.0 build --locked
./runtime.ps1 -Sdk D:\wr-sdk -Destination D:\wr-app
Copy-Item ./target/debug/webrust2-mse.exe D:\wr-app/
D:\wr-app\webrust2-mse.exe https://example.org/
~~~

prepare.ps1 clones the pinned Servo revision and stages the patch. Keep the checkout intact between builds. For later builds, activate the SDK using ./sdk/activate.ps1 -Destination D:\wr-sdk and run Cargo again. Stage the private runtime once per fresh app directory. Use the same toolchain as your installed MSVC headers require. See the [Windows build](../.github/workflows/mse.yml), [SDK notes](sdk/README.md) and [source and licensing notes](THIRD_PARTY.md).

## Measurements

Run the [local playback harness](tests/README.md) with Python and FFmpeg. It generates synthetic media without using a streaming account. Opt in to top-level media diagnostics with the following command. Use a new report path and keep the report private.

~~~powershell
D:\wr-app\webrust2-mse.exe --probe --muted --report "$env:TEMP\servo-$([guid]::NewGuid()).jsonl" 'https://www.twitch.tv/crittervision'
~~~

The probe cannot identify an ad, inspect a cross-origin child or establish a specific hardware decoder. VideoPlaybackQuality counters cover frames reported by the sink. They cannot measure every predecode or compositor drop.

## Limits

This initial API targets Window object URLs within one script thread. It lacks worker handles and direct srcObject attachment. Track activation uses the first successful nonempty append. The backend bounds each player's input and supports up to four buffers. The 1.26 backend has limited support for removing buffered content, changing an active buffer's type, negative offsets and nonzero append windows. A successful API capability check does not establish that a provider's full script, codecs, or session requirements work. No license or authentication bypass is included.
