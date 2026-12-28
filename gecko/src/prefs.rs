use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

const STREAM_PREFS: &str = r#"// WebRust2 dedicated Firefox profile.
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.startup.page", 0);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("browser.aboutwelcome.enabled", false);
user_pref("browser.newtabpage.enabled", false);
user_pref("browser.newtab.preload", false);

// This is a disposable single-site session. Do not keep spare renderers
// waiting for unrelated tabs. Site isolation and the sandbox stay enabled.
user_pref("dom.ipc.processPrelaunch.fission.number", 0);
user_pref("browser.sessionhistory.max_total_viewers", 0);
user_pref("image.mem.surfacecache.max_size_kb", 32768);

// Bound the HTTP cache separately from Gecko's media buffers.
user_pref("browser.cache.disk.enable", false);
user_pref("browser.cache.memory.capacity", 16384);

// Request the Windows Media Foundation D3D11 path without forcing unsupported hardware.
user_pref("media.wmf.dxva.d3d11.enabled", true);

user_pref("datareporting.healthreport.uploadEnabled", false);
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("app.shield.optoutstudies.enabled", false);

// Allow playback when a stream is opened from the launcher.
user_pref("media.autoplay.default", 0);
"#;

const PROBE_PREFS: &str = r#"
// Firefox publishes the assigned loopback port in MarionetteActivePort.
user_pref("marionette.port", 0);
user_pref("remote.prefs.recommended", false);
"#;

const MUTE_PREF: &str = "user_pref(\"media.volume_scale\", \"0.0\");\n";

/// Initialize an existing dedicated profile directory before Firefox starts.
pub fn write(profile: &Path, probe: bool, muted: bool) -> Result<(), String> {
    let mut contents = String::from(STREAM_PREFS);
    if probe {
        contents.push_str(PROBE_PREFS);
    }
    if muted {
        contents.push_str(MUTE_PREF);
    }

    let path = profile.join("user.js");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|error| format!("Could not create Firefox preferences ({error})"))?;

    file.write_all(contents.as_bytes())
        .map_err(|error| format!("Could not write Firefox preferences ({error})"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TestProfile(PathBuf);

    impl TestProfile {
        fn new() -> Self {
            let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
            let path = std::env::temp_dir().join(format!(
                "webrust2-prefs-{}-{}-{:?}",
                std::process::id(),
                stamp.as_nanos(),
                std::thread::current().id()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestProfile {
        fn drop(&mut self) {
            let _ = fs::remove_file(self.0.join("user.js"));
            let _ = fs::remove_dir(&self.0);
        }
    }

    #[test]
    fn probe_and_mute_settings_are_independent() {
        for (probe, muted) in [(false, false), (false, true), (true, false), (true, true)] {
            let profile = TestProfile::new();
            write(&profile.0, probe, muted).unwrap();
            let prefs = fs::read_to_string(profile.0.join("user.js")).unwrap();

            assert!(prefs.contains("user_pref(\"browser.cache.disk.enable\", false);"));
            assert!(prefs.contains("user_pref(\"media.wmf.dxva.d3d11.enabled\", true);"));
            assert_eq!(prefs.contains("user_pref(\"marionette.port\", 0);"), probe);
            assert_eq!(
                prefs.contains("user_pref(\"remote.prefs.recommended\", false);"),
                probe
            );
            assert_eq!(
                prefs.contains("user_pref(\"media.volume_scale\", \"0.0\");"),
                muted
            );
        }
    }

    #[test]
    fn refuses_to_overwrite_existing_preferences() {
        let profile = TestProfile::new();
        let path = profile.0.join("user.js");
        fs::write(&path, "// Existing user settings.\n").unwrap();

        assert!(write(&profile.0, true, true).is_err());
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "// Existing user settings.\n"
        );
    }
}
