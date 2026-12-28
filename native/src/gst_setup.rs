// SPDX-License-Identifier: MPL-2.0

use std::env;

use gstreamer::prelude::PluginFeatureExtManual;
use gstreamer::{ElementFactory, Rank};

#[cfg(windows)]
fn restrict_dll_search() -> Result<(), String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetDefaultDllDirectories(flags: u32) -> i32;
    }
    const APPLICATION_DIR: u32 = 0x200;
    const SYSTEM32: u32 = 0x800;
    // SAFETY: these documented search flags apply only to this process.
    if unsafe { SetDefaultDllDirectories(APPLICATION_DIR | SYSTEM32) } == 0 {
        return Err(format!(
            "Could not restrict native DLL loading: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

/// Configure the bundled media runtime before Servo or its worker threads start.
pub fn configure(muted: bool) -> Result<(), String> {
    #[cfg(windows)]
    restrict_dll_search()?;
    let executable = env::current_exe()
        .map_err(|error| format!("Could not locate the native executable: {error}"))?;
    let executable_dir = executable
        .parent()
        .ok_or("Could not locate the native executable directory")?;
    let plugins = executable_dir.join("gst").join("lib").join("gstreamer-1.0");
    if !plugins.join("gstcoreelements.dll").is_file() {
        return Err("Missing bundled gst/lib/gstreamer-1.0/gstcoreelements.dll".into());
    }
    let plugin_path = plugins
        .to_str()
        .ok_or("The bundled GStreamer plugin directory is not valid Unicode")?;

    // SAFETY: The native main function configures media before library or application
    // workers start and before GStreamer reads these process-local settings.
    unsafe {
        env::remove_var("GST_PLUGIN_PATH");
        env::remove_var("GST_PLUGIN_PATH_1_0");
        env::remove_var("GST_PLUGIN_LOADING_WHITELIST");
        env::remove_var("GST_PLUGIN_FEATURE_RANK");
        env::remove_var("GST_PLUGIN_SCANNER");
        env::remove_var("GST_PLUGIN_SCANNER_1_0");
        env::remove_var("GST_REGISTRY");
        env::remove_var("GST_REGISTRY_1_0");
        env::set_var("GST_PLUGIN_SYSTEM_PATH", plugin_path);
        env::set_var("GST_PLUGIN_SYSTEM_PATH_1_0", plugin_path);
        env::set_var("GST_REGISTRY_DISABLE", "yes");
        env::set_var("GST_REGISTRY_FORK", "no");
        if muted {
            env::set_var("WEBRUST2_MUTE", "1");
        } else {
            env::remove_var("WEBRUST2_MUTE");
        }
    }

    // Scan the exact directory in-process without opening a shared registry cache
    // or starting an external scanner with its own DLL search path.
    gstreamer::init().map_err(|error| format!("Could not initialize GStreamer: {error}"))?;
    let registry = gstreamer::Registry::get();
    registry.scan_path(&plugins);
    for name in ["queue", "playbin3", "msesrc"] {
        if ElementFactory::find(name).is_none() {
            return Err(format!("Missing bundled GStreamer element: {name}"));
        }
    }

    // Autoplugging still negotiates caps and can fall back to software. Do
    // not promote disabled factories or assume which decoder was selected.
    for name in [
        "d3d11h264dec",
        "d3d11h265dec",
        "d3d11vp8dec",
        "d3d11vp9dec",
        "d3d11av1dec",
    ] {
        if let Some(factory) = ElementFactory::find(name)
            && factory.rank() > Rank::NONE
        {
            factory.set_rank(factory.rank().max(Rank::PRIMARY + 2));
        }
    }
    Ok(())
}
