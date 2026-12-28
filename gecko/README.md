# WebRust2 Gecko

This experimental Windows x64 launcher opens **installed Firefox** in a separate window for a public YouTube video or Twitch channel or recording. It runs independently of Astra, Servo and WebView2. It uses the shared WebRust2 media parser to construct a direct official website URL. The regular address bar stays visible so you can see the current origin. See the [ZIP user guide](package/README.md) for setup and launch instructions.

Install [Mozilla Firefox for Windows x64](https://www.mozilla.org/firefox/all/desktop-release/) in the default machine-wide Program Files folder. The launcher checks the installed executable's location, AMD64 image type, Windows Authenticode signature and Mozilla Corporation signer. Verification uses local certificate trust data without network revocation checks. The launcher neither downloads nor bundles Firefox.

~~~powershell
./webrust2-gecko.exe 'https://www.youtube.com/watch?v=8aGhZQkoFbQ'
./webrust2-gecko.exe --muted 'https://www.twitch.tv/crittervision'
~~~

Use plain public URLs without extra parameters. Click Play if needed. The site handles ads, quality, consent and availability. Close all windows of this Firefox instance to exit. Only the starting URL is restricted. The provider sees your connection and the public address appears in process arguments. Avoid private links and sign-ins.

## Lifetime and graphics

The launcher creates a clean profile under Local AppData in `AstraWebRust2GeckoProfiles`. A Windows job controls the process tree. Firefox keeps its own sandbox. On exit the launcher attempts to remove its profile. Eight numbered slots with persistent empty lease files bound the number of profiles. A later launch retries cleanup of marked, idle slots left by a crash. Cleanup can fail on locked files, unexpected reparse points or oversized directory trees.

The profile suppresses welcome tabs and new-tab preloading, disables the HTTP disk cache and sets a 16 MiB HTTP memory cache. These settings do not cap total RAM. The [Firefox media preference](https://github.com/mozilla-firefox/firefox/blob/main/modules/libpref/init/StaticPrefList.yaml) enables D3D11 for Windows Media Foundation DXVA when supported. Firefox, the driver and the stream determine the actual compositor and decoder. Check the whole process tree at equal video quality before comparing memory. Playback alone cannot verify GPU acceleration.

## Developer playback probe

Use a trusted local test machine. Only the explicit probe requests [Firefox Marionette](https://firefox-source-docs.mozilla.org/testing/marionette/Intro.html), which opens a temporary loopback automation port. Other local processes may be able to access it during the probe. Ordinary playback does not enable this channel.

~~~powershell
$report = Join-Path $env:TEMP "gecko-$([guid]::NewGuid()).jsonl"
./webrust2-gecko.exe --probe --muted --report $report 'https://www.twitch.tv/crittervision'
Get-Content -LiteralPath $report
~~~

Use a new absolute local .jsonl path in an existing directory without junctions or other reparse points. Keep reports private. The probe allows 22 seconds for connection and sampling after launch, then closes its process tree. It measures one visible provider video on the expected page. A successful exit requires four consecutive `playing` samples with advancing media time and frame counts after drops. Navigation, a blocked player or a source change interrupts the measurement. Provider UI changes or consent screens may prevent a result even when manual playback works.

Rows include `elapsed_ms`, `expected_document` and `playing`. Video rows include dimensions, `media_time_seconds`, `total_frames` and `dropped_frames` when available. `mse_available` indicates API support. A `blob_source` by itself cannot distinguish MediaSource from a Blob. `media_source_object` checks for a directly attached MediaSource object. No row contains a page URL, profile path or page text.

Exit code 2 means invalid arguments. Code 1 covers startup, measurement or cleanup failure. Code 0 in ordinary mode indicates a clean exit and does not certify playback.

## Build from the repository root

Use Rust 1.101.0 for x86_64-pc-windows-msvc and Visual Studio C++ build tools.

~~~powershell
cargo +1.101.0 test --manifest-path gecko/Cargo.toml --release --locked
cargo +1.101.0 build --manifest-path gecko/Cargo.toml --release --locked
~~~

The [Windows workflow](../.github/workflows/gecko.yml) builds the standalone launcher and checks local contracts. Live provider playback, memory and graphics require separate measurements.

## Package a reviewed Windows build

From the repository root, use Python 3.9 or newer and the approved SHA-256 from the executable review. The output can be an existing directory or a new `.zip` path in an existing directory.

~~~powershell
python gecko/package/build_zip.py --exe 'C:\release-review\webrust2-gecko.exe' --sha256 $approvedExeSha256 --output 'dist\WebRust2-Gecko-windows-x64.zip'
~~~

The packager writes a ZIP and adjacent `.zip.sha256` with the SHA-256 of the ZIP. It preserves the supplied launcher bytes and includes the user guide and third-party notices. Archive entry order, timestamps and permissions are fixed. Packaging uses the Rust 1.101.0 notice files and the crates.io notices for the current `Cargo.lock`. Review those notices when changing the build toolchain or dependencies.

The Rust notice files come from `share/doc/rust` in the `1.101.0-x86_64-pc-windows-msvc` toolchain. The packager restores the copyright HTML byte for byte from the checked-in gzip file and includes the accompanying license texts. The crate notice file lists each locked registry package and its published notices.
