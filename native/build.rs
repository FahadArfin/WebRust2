// SPDX-License-Identifier: MPL-2.0
fn main() {
    println!("cargo:rerun-if-changed={}", file!());
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        for hint in [
            "NvOptimusEnablement",
            "AmdPowerXpressRequestHighPerformance",
        ] {
            println!("cargo:rustc-link-arg-bins=/EXPORT:{hint},DATA");
        }

        #[cfg(feature = "mse")]
        {
            println!("cargo:rerun-if-env-changed=WEBRUST2_SEGMENT_HEAP");
            if std::env::var("WEBRUST2_SEGMENT_HEAP").as_deref() == Ok("1") {
                let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .with_file_name("native")
                    .join("segment-heap.manifest");
                println!("cargo:rerun-if-changed={}", manifest.display());
                println!("cargo:rustc-link-arg-bin=webrust2-mse=/MANIFEST:EMBED,ID=1");
                println!(
                    "cargo:rustc-link-arg-bin=webrust2-mse=/MANIFESTINPUT:{}",
                    manifest.display()
                );
            }
        }
    }
}
