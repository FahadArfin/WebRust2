# Build the Windows x64 MSE prerelease ZIP

Run PowerShell 7.3 or later from the WebRust2 checkout. Collect the reviewed
Windows x64 executable, both rebuilt GStreamer DLLs and their matching
corresponding-source ZIPs. The executable and the GStreamer files can come
from separate CI artifacts. Use the same reviewed candidate and record the
build run and source revision for each input. Obtain SHA-256 values from the
reviewed artifacts. Generate both notice files from that candidate's build.
[Notice generation](../notices/README.md)

Set the paths to the independently obtained artifacts and supply their
approved digests.

```powershell
$bundle = @{
    Executable       = Join-Path $hostArtifact 'webrust2-mse.exe'
    ExecutableSha256 = $approvedHostSha256
    MseLibrary       = Join-Path $gstArtifact 'gstmse-1.0-0.dll'
    MseSha256        = $approvedMseSha256
    PlayLibrary      = Join-Path $gstArtifact 'gstplay-1.0-0.dll'
    PlaySha256       = $approvedPlaySha256
    MseSource        = Join-Path $gstArtifact 'gstmse-source.zip'
    MseSourceSha256  = $approvedMseSourceSha256
    PlaySource       = Join-Path $gstArtifact 'gstplay-source.zip'
    PlaySourceSha256 = $approvedPlaySourceSha256
    NoticesDirectory = $noticeArtifact
    Output           = 'dist/WebRust2-MSE-windows-x64.zip'
}
& ./mse/package/build.ps1 @bundle
```

The builder checks the five approved artifact digests, the expected PE types,
the identifying files in each source ZIP, and the generated Rust attribution
digest. Keep build provenance showing that each source ZIP came from the
patched tree used for its DLL. The host notices give recipients the immutable
public source location for the executable.
[GStreamer MSE source packaging](../gst/README.md) ·
[GStreamer Play source packaging](../gst/play/README.md)

The ZIP uses fixed timestamps, ordinal entry ordering, normalized line
endings for checkout scripts and documentation, and stored entries. It
includes the installer, the five supplied artifacts, the generated notices
and license text, and the scripts and pins for local GStreamer staging. Keep
the generated `.zip.sha256` with the versioned ZIP.

Use the package [installation guide](INSTALL.md) on a Windows playback
machine. The file `astra-runtime.sha256` inside the ZIP combines the pinned
stock SDK inventory with the approved replacement DLL digests. Astra's
matching build pins this inventory and the executable separately. Place
source ZIPs and staging scripts in the extracted package folder for access
during installation.
