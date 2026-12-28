# Build the local GStreamer MSE library

The native WebRust2 MSE host uses a patched GStreamer 1.26.11 MSE library. Build the Windows x64 DLL against the matching [staged MSVC SDK](../sdk/README.md). The rest of the GStreamer runtime comes from that SDK.

Use an x64 Visual Studio Developer PowerShell with PowerShell 7.3 or later, the Windows SDK, Python 3, and LLVM's `clang-cl.exe` and `lld-link.exe` on `PATH`. Start from the WebRust2 root and choose short, absolute build paths.

```powershell
$sdk = 'D:\wr-sdk'
$source = 'D:\wr-gst-source'
$dll = 'D:\wr-gst-mse'
& .\mse\sdk\stage.ps1 -Destination $sdk
& .\mse\gst\prepare.ps1 -Destination $source
& .\mse\gst\build.ps1 -Sdk $sdk -Source $source -Output $dll
& .\mse\gst\play\prepare.ps1 -Destination 'D:\wr-gst-play-source'
& .\mse\gst\play\build.ps1 -Sdk $sdk -Source 'D:\wr-gst-play-source' -Output 'D:\wr-gst-play'
& .\mse\runtime.ps1 -Sdk $sdk -PlayLibrary 'D:\wr-gst-play\gstplay-1.0-0.dll' -MseLibrary (Join-Path $dll 'gstmse-1.0-0.dll') -Destination 'D:\wr-app'
```

`prepare.ps1` applies [gstreamer-mse.patch](gstreamer-mse.patch) to the pinned upstream source. `build.ps1` reads the patched source and SDK, generates the enum registration code with the SDK's `glib-mkenums`, and links the MSE library with the SDK import libraries. It compares the x64 DLL's export names and ordinals with the upstream DLL and requires the additional `gst_webrust2_mse_revision` export and two signed timestamp-offset accessors. Revision 2 supports negative offsets in segments mode and retains the original unsigned SDK API. The output directory contains only `gstmse-1.0-0.dll`. The script prints its SHA-256.

The playback task drops its reference to each dequeued sample when the downstream push completes or stops. Events transfer ownership to the pad. Caps-change events and the initial-caps property use the borrowing and copying conventions of their respective APIs. The [sample ownership check](../tests/README.md#mediasource-sample-ownership) exercises the library after installation or a local build.

Stage the DLL in the private local runtime using `runtime.ps1`. The prerelease package ships each rebuilt DLL with its corresponding source and rebuild instructions. Keep the staged SDK and the private runtime out of distribution archives. For source provenance and license terms, see [THIRD_PARTY.md](../THIRD_PARTY.md).

## Create the corresponding source archive

Use the same patched source directory passed to `build.ps1`.

```powershell
& .\mse\gst\source.ps1 -Source $source -Output 'D:\gstmse-1.26.11-source.zip'
```

The ZIP contains the MSE sources, its build definitions, the local DLL build script, and the upstream [LGPL 2.1 text](COPYING.LGPL-2.1). Its README gives the rebuild command. It omits generated binaries and developer SDK files.
