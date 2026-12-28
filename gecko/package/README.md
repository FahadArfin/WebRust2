# WebRust2 Gecko for Windows x64

WebRust2 Gecko is an experimental launcher for opening public YouTube videos and public Twitch channels or recordings in a separate Firefox window. Firefox is installed separately. The launcher runs independently of Astra, Servo and WebView2.

## Set up and open a video

1. Install [Mozilla Firefox for Windows x64](https://www.mozilla.org/firefox/all/desktop-release/) machine-wide in the default Program Files folder. The launcher expects `Mozilla Firefox\firefox.exe` there and checks the executable's x64 format and Mozilla Corporation Authenticode signature against Windows' local trust data.
2. Extract the ZIP. Open PowerShell in the extracted folder.
3. Run the following commands and paste one public HTTPS video link when prompted.

   ```powershell
   $url = Read-Host 'Public YouTube or Twitch URL'
   .\webrust2-gecko.exe $url
   ```

   YouTube watch links should contain only the `v` parameter. Plain YouTube Shorts, live and `youtu.be` links and Twitch channel and `/videos/` links are also accepted. Remove extra parameters and fragments. Use `.\webrust2-gecko.exe --muted $url` for a muted session.

4. Click Play or handle any consent prompt in Firefox. Close all windows from this launch when finished.

Firefox uses a fresh profile under `%LOCALAPPDATA%\AstraWebRust2GeckoProfiles`. The launcher attempts to remove the profile when the session ends. Firefox's address bar remains available and the URL restriction applies to the starting page. The provider sees your connection, and the public URL is visible in local process arguments. Use public links and stay signed out.

The video provider controls playback, ads, availability and quality. A successful launcher exit reports that the session closed cleanly. Graphics behavior depends on Firefox, the drivers and the stream.

See [third-party notices](THIRD-PARTY-NOTICES.txt) and [Rust standard library notices](licenses/rust-1.101.0/COPYRIGHT-library.html).
