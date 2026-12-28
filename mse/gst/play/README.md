# Build the local GStreamer Play library

The replacement `gstplay-1.0-0.dll` backports an idempotent disposal guard from
[GStreamer MR !13022](https://github.com/GStreamer/gstreamer/commit/b8b17c948de515f72e91552e1f8607d370e8ba84).
When Servo explicitly disposes its player, GObject calls dispose again on the
final unref. The guard checks the API bus before flushing it on either call.
Servo retains its existing thread join and seek wakeup in the explicit path.

Use PowerShell 7.3 or later in an x64 Visual Studio Developer PowerShell, with
the Windows SDK, Git, `clang-cl.exe`, and `lld-link.exe` on `PATH`. Stage the
matching [GStreamer 1.26.11 Windows x64 MSVC SDK](../../sdk/README.md).
From the WebRust2 root, choose short, absolute paths.

```powershell
$sdk = 'D:\wr-sdk'
$source = 'D:\wr-gst-play-source'
$dll = 'D:\wr-gst-play'
& .\mse\gst\play\prepare.ps1 -Destination $source
& .\mse\gst\play\build.ps1 -Sdk $sdk -Source $source -Output $dll
& .\mse\gst\play\source.ps1 -Source $source -Output 'D:\gstplay-1.26.11-source.zip'
```

`prepare.ps1` applies the backport to pinned upstream source. `build.ps1`
compares the replacement DLL's 149 x64 export names and ordinals against the
SDK binary and prints the replacement's SHA-256. The corresponding-source
archive contains the patched sources, patch, build script, rebuild command,
and license text.
