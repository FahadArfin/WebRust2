# WebRust2 MSE third-party notices

Generate the notices from the same prepared Servo checkout, MSE Cargo workspace, and Rust toolchain used to build the Windows x64 executable. Run with Python 3.11 or newer from the `mse` directory after Cargo has populated its local cache. Pass the public immutable URL through which recipients can obtain the matching WebRust2 and modified Servo source.

~~~powershell
python notices/collect.py --source-url $publishedSourceUrl --output D:/wr-notices/THIRD_PARTY_NOTICES.txt
~~~

For an ANGLE distribution, build with the same Cargo feature and set `ZLIB_NO_VCPKG=1` in the build environment so `libz-sys` compiles its bundled zlib. Pass the staged directory containing the exact DLLs that will ship.

~~~powershell
python notices/collect.py --features angle --angle-dll-dir D:/wr-app --source-url $publishedSourceUrl --output D:/wr-app/THIRD_PARTY_NOTICES.txt
~~~

The collector writes `THIRD_PARTY_NOTICES.txt` and `RUST-STANDARD-LIBRARY-COPYRIGHT.html` into the same directory. Include both with the executable. Rerun with `--check` and the same inputs to compare both files byte for byte. The default run exits unsuccessfully if it identifies a coverage gap. Use `--allow-incomplete` for local review copies.

For a short-path build checkout, pass `--manifest E:/build/mse/Cargo.toml`. Cargo resolves Servo through that manifest's `upstream` directory. Pass `--servo-patch` if the patch lives outside that directory. If the build used a downloaded SpiderMonkey static archive, pass its exact file with `--mozjs-archive` to record its SHA-256 in the notices. The command reads local Cargo and Rust binaries from the active PATH or Cargo home. Use `--cargo`, `--cargo-home` and `--toolchain` for an explicit setup. The pinned build uses Rust 1.101.0.

## What the collector verifies

- Runs Cargo metadata offline with the build lockfile and the Windows x64 MSVC platform filter. It walks normal and build edges, includes procedural macros, and omits dev edges. Cargo's resolved features can include packages that contribute no linked code.
- Verifies the SHA-256 of each registry archive against `Cargo.lock`. It reads the archives directly, attributes their notice documents to individual packages, and embeds each unique text once. It covers nested vendor documents such as AWS-LC, SpiderMonkey, zlib, and zstd and the SQLite amalgamation's embedded public-domain dedication.
- For ANGLE, verifies the resolved `mozangle 0.7.1` DLL build and its `libz-sys 1.1.33` stock-zlib dependency. It records the SHA-256 of both staged x64 DLLs. It reads the ANGLE terms, Firefox provenance, Chromium base, trace and compression notices, xxHash, PMurHash, volk, SystemInfo, Khronos API and Vulkan-Headers notices, and the SwiftShader header from the verified crate. It includes the generated Bison parser skeleton exception and the accompanying GPL terms from the pinned Bison 3.8.2 source. The Chromium BSD text comes from the Chromium revision named in the packaged ANGLE revision's DEPS file. [ANGLE DEPS](https://github.com/google/angle/blob/ceec659ac60b0c8ee9d9c602ca1a878ec1d3a88f/DEPS)
- Compares current Servo Git blob IDs with the full-index patch, checks the upstream revision, and records the patch and lockfile SHA-256. It includes Servo's MPL text, WHATWG terms, vendored PLY header, and embedded data notices. The pinned Public Suffix List reproduces Servo's baked domain list after its generator strips comments and applies IDNA encoding. The Chromium HSTS data notice follows the Chromium source named by Servo's generator.
- Uses checksum-pinned releases for supplementary texts. The archive's VCS data establishes the corresponding release commit. For the extracted SpiderMonkey ICU normalizer data, its source header identifies ICU4X. The supplement is the ICU4X release license and matches the bytes shipped in the same SpiderMonkey release's sibling ICU collator-data crate.
- Uses verified Cargo manifest SPDX declarations as the basis for standard terms when the exact crate and release source provide only that declaration. The digest of each manifest and the recorded release source appear with the attribution. The collector selects Apache-2.0 for `build-parallel 0.1.2` and `nom-rfc8288 0.4.0`, and supplies standard MIT terms for `void 1.0.2`. The crate's own author attribution appears separately when provided. In `void`, the later dual-license commit is on a divergent branch. The MIT declaration and author come from the released 1.0.2 package.
- Includes the Rust standard-library attribution shipped with the exact toolchain. Local `webrust2-media` is first-party WebRust2 source when the path dependency resolves to the project's sibling `media` directory.

## Release evidence

The generated Cargo notices cover the build inputs described above. Record how the candidate executable was produced and verify that the public source corresponds to it. Publish the matching MPL-covered files and modifications with their notices, including any distinct MPL-covered third-party source used in the executable. For a prebuilt SpiderMonkey input, keep the original archive hash and build provenance, and verify that its pinned source covers the actual static libraries linked. The locked `mozjs_sys` crate contains a vendored Mozilla source tree, and the tagged upstream release identifies the prebuilt archive. [MPL 2.0 terms](https://www.mozilla.org/en-US/MPL/2.0/) · [SpiderMonkey build release](https://github.com/servo/mozjs/releases/tag/mozjs-sys-v153.8.0-0)

Record and review externally supplied libraries from the final executable and archive. The GStreamer SDK and separately rebuilt gstmse DLL have their own source and redistribution terms. Any Microsoft redistributable included in the payload also requires its applicable terms. [WebRust2 third-party documentation](../THIRD_PARTY.md)

For ANGLE, retain build records that tie both DLLs to the locked Cargo build and its bundled `libz-sys` build. The notice collector verifies the source inputs and staged DLL hashes. Establish linkage provenance from the build records and review any separately shipped dependency through the release packaging checks.
