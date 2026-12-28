// SPDX-License-Identifier: MPL-2.0

use std::env;
#[cfg(windows)]
use std::fs;
#[cfg(windows)]
use std::os::windows::fs::MetadataExt;
#[cfg(windows)]
use std::path::Path;

use gstreamer::prelude::PluginFeatureExtManual;
use gstreamer::{ElementFactory, Rank};

// DLLs from mse/runtime.sha256 used by focused playback. Servo's MSE and
// progressive pipelines share the playback, demuxer, decoder and sink plugins.
#[cfg(windows)]
const PLAYER_PLUGINS: &[&str] = &[
    "gstcoreelements.dll",
    "gsttypefindfunctions.dll",
    "gstapp.dll",
    "gstplayback.dll",
    "gstpbtypes.dll",
    "gstmse.dll",
    "gstgio.dll",
    "gstisomp4.dll",
    "gstmatroska.dll",
    "gstogg.dll",
    "gstwavparse.dll",
    "gstid3demux.dll",
    "gstsubparse.dll",
    "gstaudioparsers.dll",
    "gstvideoparsersbad.dll",
    "gstd3d11.dll",
    "gstlibav.dll",
    "gstdav1d.dll",
    "gstvpx.dll",
    "gstopus.dll",
    "gstopusparse.dll",
    "gsttheora.dll",
    "gstvorbis.dll",
    "gstautodetect.dll",
    "gstaudioconvert.dll",
    "gstaudioresample.dll",
    "gstvolume.dll",
    "gstwasapi.dll",
    "gstwasapi2.dll",
    "gstaudiobuffersplit.dll",
    "gstaudiomixer.dll",
    "gstinterleave.dll",
    "gstproxy.dll",
    "gstswitchbin.dll",
    "gstdeinterlace.dll",
    "gstvideoconvertscale.dll",
    "gstvideofilter.dll",
    "gstvideorate.dll",
];

#[cfg(windows)]
fn local_metadata(path: &Path) -> Result<Option<fs::Metadata>, String> {
    const REPARSE_POINT: u32 = 0x400;
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Could not inspect {}: {error}", path.display())),
    };
    if metadata.file_attributes() & REPARSE_POINT != 0 {
        return Err(format!(
            "Unexpected reparse point in bundled media runtime: {}",
            path.display()
        ));
    }
    Ok(Some(metadata))
}

#[cfg(windows)]
fn load_player_plugins(plugins: &Path) -> Result<bool, String> {
    for name in PLAYER_PLUGINS {
        let path = plugins.join(name);
        let Some(metadata) = local_metadata(&path)? else {
            continue;
        };
        if !metadata.is_file() {
            return Err(format!(
                "Expected a bundled GStreamer DLL: {}",
                path.display()
            ));
        }
        // Loading the file also adds it to the default registry.
        if let Err(error) = gstreamer::Plugin::load_file(&path) {
            eprintln!("Could not load bundled GStreamer plugin {name}: {error}");
        }
    }

    // These factories cover MSE intake, MP4 and WebM, software decode, and
    // the system-memory video and audio chains. D3D11 factories depend on
    // the available adapter and remain optional.
    for name in [
        "queue",
        "appsrc",
        "appsink",
        "playbin3",
        "decodebin3",
        "parsebin",
        "msesrc",
        "qtdemux",
        "matroskademux",
        "aacparse",
        "h264parse",
        "av1parse",
        "vp9parse",
        "avdec_aac",
        "avdec_h264",
        "dav1ddec",
        "vp9dec",
        "opusdec",
        "autoaudiosink",
        "audioconvert",
        "audioresample",
        "videoconvert",
    ] {
        if !ElementFactory::find(name).is_some_and(|factory| factory.load().is_ok()) {
            eprintln!("Lightweight GStreamer profile is missing {name}, scanning bundled plugins");
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(windows)]
fn restrict_dll_search() -> Result<(), String> {
    use std::mem::size_of;
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetProcessMitigationPolicy, ProcessImageLoadPolicy,
        SetProcessMitigationPolicy,
    };

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetDefaultDllDirectories(flags: u32) -> i32;
    }
    const APPLICATION_DIR: u32 = 0x200;
    const SYSTEM32: u32 = 0x800;
    const NO_REMOTE_IMAGES: u32 = 0x1;
    // SAFETY: these documented search flags apply only to this process.
    if unsafe { SetDefaultDllDirectories(APPLICATION_DIR | SYSTEM32) } == 0 {
        return Err(format!(
            "Could not restrict native DLL loading: {}",
            std::io::Error::last_os_error()
        ));
    }

    // PROCESS_MITIGATION_IMAGE_LOAD_POLICY consists of one DWORD of flags.
    let read_image_policy = || {
        let mut flags = 0_u32;
        // SAFETY: the current-process handle is valid and the DWORD is writable.
        if unsafe {
            GetProcessMitigationPolicy(
                GetCurrentProcess(),
                ProcessImageLoadPolicy,
                (&raw mut flags).cast(),
                size_of::<u32>(),
            )
        } == 0
        {
            return Err(format!(
                "Could not read the native image load policy: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(flags)
    };

    let flags = read_image_policy()?;
    if flags & NO_REMOTE_IMAGES != 0 {
        return Ok(());
    }
    let flags = flags | NO_REMOTE_IMAGES;
    // SAFETY: the call reads one initialized DWORD and affects only this process.
    if unsafe {
        SetProcessMitigationPolicy(
            ProcessImageLoadPolicy,
            (&raw const flags).cast(),
            size_of::<u32>(),
        )
    } == 0
    {
        return Err(format!(
            "Could not block remote native image loads: {}",
            std::io::Error::last_os_error()
        ));
    }
    if read_image_policy()? & NO_REMOTE_IMAGES == 0 {
        return Err("Windows did not enable the remote native image load restriction".into());
    }
    Ok(())
}

/// Configure the bundled media runtime before Servo or its worker threads start.
pub fn configure(muted: bool, lightweight: bool) -> Result<(), String> {
    #[cfg(windows)]
    restrict_dll_search()?;
    let executable = env::current_exe()
        .map_err(|error| format!("Could not locate the native executable: {error}"))?;
    let executable_dir = executable
        .parent()
        .ok_or("Could not locate the native executable directory")?;
    let gst_dir = executable_dir.join("gst");
    let lib_dir = gst_dir.join("lib");
    let plugins = lib_dir.join("gstreamer-1.0");
    #[cfg(windows)]
    if lightweight {
        for directory in [&gst_dir, &lib_dir, &plugins] {
            if !local_metadata(directory)?.is_some_and(|metadata| metadata.is_dir()) {
                return Err(format!(
                    "Expected a bundled media directory: {}",
                    directory.display()
                ));
            }
        }
    }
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
        // Native decode + GPU color conversion + WGL presentation when
        // supported. An explicit 0 keeps the original software handoff.
        if lightweight && env::var_os("WEBRUST2_D3D11_INTEROP").is_none() {
            env::set_var("WEBRUST2_D3D11_INTEROP", "1");
        }
        if lightweight && env::var_os("WEBRUST2_MSE_BACK_SECONDS").is_none() {
            env::set_var("WEBRUST2_MSE_BACK_SECONDS", "6");
        }
        if muted {
            env::set_var("WEBRUST2_MUTE", "1");
        } else {
            env::remove_var("WEBRUST2_MUTE");
        }
    }

    gstreamer::init().map_err(|error| format!("Could not initialize GStreamer: {error}"))?;
    #[cfg(windows)]
    let player_loaded = lightweight
        && env::var_os("WEBRUST2_ALL_PLUGINS").as_deref() != Some(std::ffi::OsStr::new("1"))
        && load_player_plugins(&plugins)?;
    #[cfg(not(windows))]
    let player_loaded = {
        let _ = lightweight;
        false
    };

    if !player_loaded {
        #[cfg(windows)]
        if lightweight {
            // The staged bundle is flat. Guard the recursive fallback scan
            // against directories and links into other installations.
            let entries = fs::read_dir(&plugins)
                .map_err(|error| format!("Could not inspect bundled GStreamer plugins: {error}"))?;
            for entry in entries {
                let path = entry
                    .map_err(|error| {
                        format!("Could not inspect bundled GStreamer plugins: {error}")
                    })?
                    .path();
                if !local_metadata(&path)?.is_some_and(|metadata| metadata.is_file()) {
                    return Err(format!(
                        "Unexpected entry in bundled GStreamer plugins: {}",
                        path.display()
                    ));
                }
            }
        }
        // This in-process scan reuses any plugins registered by direct loading.
        // GStreamer runs with registry caching and external scanning disabled.
        gstreamer::Registry::get().scan_path(&plugins);
    }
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
