# WebRust2 MSE for Windows x64

This prerelease runs the native Servo and GStreamer playback host. It uses
a private media runtime. Use x64 PowerShell 7.3 or later on Windows.

Verify the ZIP against the SHA-256 value from the versioned release before
extracting or running its scripts. For example, after saving the published
ZIP and checksum together, run the following from their directory.

```powershell
$zip = 'WebRust2-MSE-windows-x64.zip'
$expected = ((Get-Content -LiteralPath "$zip.sha256" -Raw).Trim() -split '\s+', 2)[0]
if ($expected -notmatch '^[0-9a-fA-F]{64}$' -or
    (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ine $expected) {
    throw 'The downloaded WebRust2 ZIP failed SHA-256 verification.'
}
Expand-Archive -LiteralPath $zip -DestinationPath 'WebRust2-MSE-package'
Set-Location -LiteralPath 'WebRust2-MSE-package'
```

For a standalone installation, choose a fresh directory on a local drive.

```powershell
$app = Join-Path $env:LOCALAPPDATA 'WebRust2-MSE'
.\install.ps1 -Destination $app
$url = Read-Host 'Public YouTube video or Twitch stream URL'
& (Join-Path $app 'webrust2-mse.exe') --lightweight $url
```

For Astra integration, select the folder that contains `astra.exe`. The
installer creates `WebRust2\mse` there. Use the matching Astra build that
pins the prerelease's executable and private runtime.

```powershell
$astra = Read-Host 'Directory containing astra.exe'
.\install.ps1 -AstraDirectory $astra
$url = Read-Host 'Public YouTube video or Twitch stream URL'
& (Join-Path $astra 'astra.exe') --webrust2-mse $url
```

The installer checks the extracted package and stages the pinned GStreamer
1.26.11 Windows x64 MSVC runtime and development MSIs. The upstream installers
are downloaded and verified before administrative extraction. Pass `-Sdk`
with an existing staged SDK to reuse it, or pass `-PackageDirectory` with
both matching upstream MSIs to install offline. The app directory receives
the verified private DLLs and plugins, executable, and notices. A package
with ANGLE includes both `libEGL.dll` and `libGLESv2.dll`. The installer
verifies their hashes and places them beside the executable. The app
directory's `SHA256SUMS` describes the installed files. Preserve the extracted
package if you want local copies of the corresponding library sources.

Use public media while testing. Availability and decoder selection depend on
the provider, stream, and graphics driver. Close the app window to end its
session. If Windows requires a Microsoft Visual C++ runtime, obtain it from
Microsoft.
[Microsoft Visual C++ Redistributable](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist/)

[Host license](LICENSE) · [Cargo and Servo notices](THIRD_PARTY_NOTICES.txt) ·
[Rust standard library notices](RUST-STANDARD-LIBRARY-COPYRIGHT.html) ·
[GStreamer LGPL 2.1](gst/COPYING.LGPL-2.1) ·
[MSE corresponding source](sources/gstmse-source.zip) ·
[Play corresponding source](sources/gstplay-source.zip)
