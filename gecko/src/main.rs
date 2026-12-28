//! One isolated Firefox instance. Only the explicit probe uses Marionette.

#[cfg(not(all(windows, target_arch = "x86_64")))]
compile_error!("WebRust2 Gecko requires x64 Windows.");

mod cli;
mod discovery;
mod prefs;
mod profile;
mod protocol;
mod sample;
mod session;

use std::{
    env,
    fs::File,
    io::Write,
    path::Path,
    process::{Command, ExitCode},
    thread,
    time::{Duration, Instant},
};

use cli::Options;
use profile::Profile;
use session::Session;
use windows_sys::Win32::System::LibraryLoader::{
    SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

fn main() -> ExitCode {
    let options = match cli::parse(env::args_os().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    match run(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("WebRust2 Gecko: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(options: Options) -> Result<(), String> {
    // Only this launcher is affected. Firefox loads its own packaged libraries.
    if unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) } == 0 {
        return Err("Cannot restrict the DLL search path.".into());
    }
    let firefox = discovery::locate()?;
    let report = options
        .report
        .as_deref()
        .map(cli::create_report)
        .transpose()?;
    let profile = Profile::create()?;
    // The entire process tree must finish before we try to delete profile files.
    let result = playback(&firefox, profile.path(), &options, report);
    if let Err(cleanup) = profile.close() {
        return Err(match result {
            Ok(()) => cleanup,
            Err(reason) => format!("{reason} {cleanup}"),
        });
    }
    result
}

fn command(firefox: &Path, profile: &Path, website: &str, probe: bool) -> Command {
    let mut command = Command::new(firefox);
    // --wait-for-browser keeps Firefox's Windows launcher until the browser exits.
    // --new-instance prevents the URL from going to an already-running browser.
    command
        .current_dir(firefox.parent().expect("verified absolute Firefox path"))
        .args(["--wait-for-browser", "--new-instance", "--profile"])
        .arg(profile);
    if probe {
        command.arg("--marionette");
    }
    command.args(["--new-window", website]);
    command
}

fn playback(
    firefox: &Path,
    profile: &Path,
    options: &Options,
    report: Option<File>,
) -> Result<(), String> {
    let probe = report.is_some();
    prefs::write(profile, probe, options.muted)?;
    let mut browser = Session::launch(&mut command(firefox, profile, &options.website, probe))?;
    if let Some(file) = report {
        return measure(&mut browser, profile, &options.website, file);
    }
    if browser.wait()?.success() {
        Ok(())
    } else {
        Err("Firefox exited unsuccessfully.".into())
    }
}

fn measure(
    browser: &mut Session,
    profile: &Path,
    website: &str,
    mut file: File,
) -> Result<(), String> {
    let started = Instant::now();
    let deadline = started + Duration::from_secs(22);
    let mut client = protocol::Client::connect(profile, deadline)?;
    let script = sample::script(website, true);
    let mut tracker = sample::Tracker::default();
    let mut consecutive = 0;
    while Instant::now() < deadline {
        if browser.try_wait()?.is_some() {
            return Err("Firefox closed during the playback probe.".into());
        }
        let raw = client.evaluate(&script, deadline)?;
        // A navigation may destroy the document while its script is running.
        // Treat it as a lost sample and reset the continuity check.
        let (mut row, playing) = tracker.observe(if raw.is_null() {
            serde_json::json!({"expected_document": false})
        } else {
            raw
        })?;
        row["playing"] = playing.into();
        row["elapsed_ms"] = (started.elapsed().as_millis() as u64).into();
        writeln!(file, "{row}")
            .and_then(|()| file.flush())
            .map_err(|_| "Cannot write playback report.")?;
        consecutive = if playing { consecutive + 1 } else { 0 };
        // Four positive samples leave at least three full sampling intervals
        // for an external whole-process-tree memory measurement.
        if consecutive == 4 {
            return Ok(());
        }
        thread::sleep(
            Duration::from_secs(1).min(deadline.saturating_duration_since(Instant::now())),
        );
    }
    Err("The probe did not observe sustained advancing video frames and media time.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_probe_opens_the_test_control_channel() {
        let exe = Path::new(r"C:\Program Files\Mozilla Firefox\firefox.exe");
        let profile = Path::new(r"C:\Temp\test profile");
        let website = "https://www.twitch.tv/crittervision";
        for probe in [false, true] {
            let launch = command(exe, profile, website, probe);
            assert_eq!(launch.get_program(), exe);
            assert_eq!(launch.get_current_dir(), exe.parent());
            let mut expected = vec![
                "--wait-for-browser",
                "--new-instance",
                "--profile",
                profile.to_str().unwrap(),
            ];
            if probe {
                expected.push("--marionette");
            }
            expected.extend(["--new-window", website]);
            assert!(launch.get_args().eq(expected));
        }
    }
}
