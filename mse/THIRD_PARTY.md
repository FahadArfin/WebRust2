# Third-party software for the native MSE experiment

## GStreamer 1.26.11 on Windows x64

Obtain the x64 MSVC SDK directly from the [GStreamer 1.26.11 Windows archive](https://gstreamer.freedesktop.org/pkg/windows/1.26.11/msvc/). Check each MSI with `Get-FileHash -Algorithm SHA256` against the matching `.sha256sum` in that archive. The archive also carries detached signatures.

- `gstreamer-1.0-msvc-x86_64-1.26.11.msi` supplies the runtime DLLs and plugins needed on the playback machine.
- `gstreamer-1.0-devel-msvc-x86_64-1.26.11.msi` adds the headers, import libraries, and pkg-config metadata for developers. Use both packages in the same SDK directory and preserve its layout. [Upstream Windows installation instructions](https://gstreamer.freedesktop.org/documentation/installing/on-windows.html)

Keep the SDK outside the checkout and WebRust2 distribution archives. Run `mse/sdk/verify.ps1 -Destination <absolute-sdk-path>` to verify the SDK, and run `mse/sdk/activate.ps1 -Destination <absolute-sdk-path>` in the PowerShell session used for the native MSE build and playback. Obtain any required MSVC runtime from [Microsoft's Visual C++ Redistributable downloads](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist/).

GStreamer upstream code is generally under LGPL 2.1. SDK components and optional plugins can bring additional license terms and codec patent considerations. The [1.26.11 release announcement](https://discourse.gstreamer.org/t/gstreamer-1-26-11-old-stable-bug-fix-release/5758) indexes module source tarballs and SHA-256 hashes, including core and `gst-plugins-bad` (which contains `msesrc`). [GStreamer's licensing notes](https://github.com/GStreamer/gstreamer/blob/main/subprojects/gst-docs/markdown/legal-information.md)

The local runtime uses a rebuilt `gstmse-1.0-0.dll`. The pinned 1.26.11 source, GStreamer MSE patch, and local build script identify the corresponding source. Generate the corresponding source ZIP from the same patched tree used to build the DLL. [GStreamer MSE patch](gst/gstreamer-mse.patch) · [Build and source archive instructions](gst/README.md) · [Upstream LGPL 2.1 text](gst/COPYING.LGPL-2.1)

If a future Windows package includes an MSI, merge modules, or individual DLLs, inventory the exact payload and its dependencies. Include the applicable notices and license texts and arrange access to the corresponding LGPL library source, including patches and build scripts, under the applicable license terms. Where relying on LGPL §6(b), verify that recipients can use an interface-compatible replacement and that the application terms permit modification for their own use and reverse engineering for debugging those modifications. Cerbero recipes and package configuration identify additional inputs beyond GStreamer module tarballs. Review Microsoft runtime redistribution under the applicable Visual Studio license if including it. [GStreamer Windows deployment](https://gstreamer.freedesktop.org/documentation/deploying/windows.html) · [Cerbero build documentation](https://gstreamer.freedesktop.org/documentation/installing/building-from-source-using-cerbero.html) · [LGPL 2.1](https://opensource.org/license/lgpl-2.1) · [Microsoft redistribution terms](https://learn.microsoft.com/en-us/cpp/windows/redistributing-visual-cpp-files)

## Modified Servo 0.9.0

The experiment uses a locally modified checkout of [Servo v0.9.0](https://github.com/servo/servo/releases/tag/v0.9.0), including the `servo` Cargo package published under [MPL 2.0](https://docs.rs/crate/servo/0.9.0/source/Cargo.toml). Preserve the applicable upstream license and notices in the modified source. The Cargo dependencies and build inputs retain their own license terms.

For any distribution of the modified executable, record the upstream revision, the exact patched source revision, and the Cargo lockfile used for the build. Publish the matching MPL-covered source, including the modifications, under MPL 2.0 as an immutable source archive or accessible commit. Include the license and a direct source link in the package notices and on the release page. Check that recipients can obtain the source and license without signing in. [Mozilla MPL 2.0 §§3.1–3.4](https://www.mozilla.org/en-US/MPL/2.0/) · [Mozilla distribution FAQ](https://www.mozilla.org/en-US/MPL/2.0/FAQ/)

## ANGLE

The Windows streaming build uses `mozangle 0.7.1` to produce `libEGL.dll` and `libGLESv2.dll` from the locked source. Build with `ZLIB_NO_VCPKG=1` for the bundled zlib source. Package these DLLs from the same Cargo invocation as the executable. The [notice collector](notices/README.md) records both SHA-256 hashes and includes the relevant upstream notices.

## Backend limits

This is a developer backend for clear media on the experimental Servo host. `msesrc` supplies media samples to GStreamer. The installed demuxers and decoders determine which MP4 and WebM streams can play. Use fixture playback to confirm the supported combinations. [GStreamer MSE source](https://gstreamer.freedesktop.org/documentation/mse/index.html)

The Direct3D 11 plugin registers hardware decoders according to the adapter and driver. SDK verification shows which elements are available. Confirm hardware decode for each playback test from its selected decoder. [GStreamer Direct3D 11 plugin](https://gstreamer.freedesktop.org/documentation/d3d11/index.html)
