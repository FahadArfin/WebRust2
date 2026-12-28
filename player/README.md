# WebRust2 Player 0.1.0

Extract the ZIP on Windows x64. Install the [Evergreen WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) if needed. Run one command from PowerShell in the extracted directory.

~~~powershell
./webrust2-player.exe 'https://www.youtube.com/watch?v=8aGhZQkoFbQ'
./webrust2-player.exe 'https://www.twitch.tv/crittervision'
~~~

Use a plain public HTTPS video or channel link. Click Play if autoplay is blocked. For chat, sign-in, playlists or videos with embedding disabled, use the full site in Astra. The provider handles ads, buffering and quality. Close the window to exit.

## Memory and privacy

The Rust host uses the shared WebRust2 media library to load the official embedded player in a disposable WebView2 profile. Only this host and its WebView2 process group are needed. Neither Astra nor Servo runs alongside it. D3D11 is requested. Hardware decoding depends on the runtime, stream and driver.

The provider sees the connection and the URL is visible in process arguments. Use public links only. Profile cleanup is best effort on abnormal exit. This experimental build is unsigned and has no automatic updater.

Compact JavaScript is on by default. Add --standard-js to compare the runtime defaults or --muted for silent playback. To collect local timing and frame counts use --probe with --report and a new absolute JSONL path. Keep the report private.

~~~powershell
./webrust2-player.exe --muted --probe --report "$env:TEMP\wrp-$([guid]::NewGuid()).jsonl" 'https://www.twitch.tv/crittervision'
~~~

### Short Windows measurements

Median private working set across the whole process group over three seconds of moving video on an isolated desktop. Frame counts cover the observed interval. Startup and sustained viewing can use more memory.

| Service | JavaScript | Resolution | MiB | Frames advanced | Additional drops |
|---|---|---|---:|---:|---:|
| Twitch | Compact | 720p | 326.2 | 90 | 0 |
| Twitch | Standard | 720p | 350.9 | 90 | 0 |
| YouTube | Compact | 720p | 208.5 | 100 | 1 |
| YouTube | Standard | 480p | 214.1 | 75 | 0 |

The two YouTube runs delivered different resolutions. Only Twitch matched, and a single pair cannot establish typical savings. All four measured runs closed normally and removed their profiles. The measurements do not establish a specific decoder for this standalone build.

Build the player from the WebRust2 repository root with cargo build --manifest-path player/Cargo.toml --release --locked. The [Windows build](https://github.com/FahadArfin/WebRust2/actions/runs/52216421610) produced the tested executable. Its SHA-256 is 84a04f2b89366c4041a0c06c1e84fd22c6f43cbdff08e6cd8117031a011c1bf5.
