# Windows GStreamer SDK for MSE

Run these commands from the WebRust2 root in a Windows x64 PowerShell session.
Choose a short, writable, empty local directory outside the checkout.

```powershell
$sdk = 'C:\build\gst-1.26.11'
& .\mse\sdk\stage.ps1 -Destination $sdk
& $env:PKG_CONFIG --libs gstreamer-mse-1.0 gstreamer-play-1.0
```

Staging downloads the [official MSVC x64 runtime and development MSIs](https://gstreamer.freedesktop.org/data/pkg/windows/1.26.11/msvc/)
with Windows `curl.exe`, checks each SHA-256 against its pin in `stage.ps1`,
then uses [Windows Installer administrative extraction](https://learn.microsoft.com/windows/win32/msi/administrative-installation)
to assemble both payloads. It runs the component checks and activates the
result in the calling process. It does not register an installed product or
change the machine or user environment. The optional `-PackageDirectory`
accepts a local directory containing both original MSI filenames and enforces
the same hashes.

On subsequent runs, `stage.ps1` checks the package pins recorded in
`.astra-gstreamer.sha256` and reruns component checks. The marker records
the input hashes only. Use a trusted SDK cache or stage into a fresh directory.
Keep the SDK, installers, and generated plugin registries outside source and
release archives. Review both upstream checksum files when updating the pin.

## Build and run

Run Cargo and the browser in the activated session. For a new PowerShell
process, including a later CI step, activate the same SDK again.

```powershell
& .\mse\sdk\activate.ps1 -Destination $sdk
& .\mse\sdk\verify.ps1 -Destination $sdk
```

Activation prepends `bin` to `PATH`, sets `GSTREAMER_1_0_ROOT_MSVC_X86_64`,
and selects the SDK's `pkg-config.exe` and metadata for the native
`x86_64-pc-windows-msvc` target. It clears inherited pkg-config sysroot
overrides and points GStreamer to the staged plugin directory, scanner,
and a writable SDK-local plugin registry. A separate shell keeps these
settings scoped to the build.

Verification checks the MSE and Play headers, import libraries, x64 DLLs,
pkg-config versions and linker flags, and the origins of the GStreamer
plugins. It requires the D3D11 plugin and checks for H.264 and VP9 decoder
factories when the host adapter supports them. It also checks MSE, playback,
H.264, VP9, AAC, Opus, and WebM demuxing. These checks establish component
availability. Browser playback and hardware decoding require separate
runtime tests.
