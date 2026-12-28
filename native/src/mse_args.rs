// SPDX-License-Identifier: MPL-2.0

use std::fs::{File, OpenOptions};
use std::path::Path;

use url::Url;

use super::destination;

pub const USAGE: &str = "Usage: webrust2-mse [--muted] <URL>\n       webrust2-mse --probe [--muted] --report <new absolute .jsonl path> <URL>";

pub struct Args {
    pub url: Url,
    pub muted: bool,
    pub report: Option<File>,
}

pub fn parse() -> Result<Args, String> {
    parse_from(std::env::args_os().skip(1))
}

fn parse_from(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<Args, String> {
    let mut probe = false;
    let mut muted = false;
    let mut report_path = None;

    let url = loop {
        let arg = args.next().ok_or("Missing destination URL")?;
        match arg.to_str() {
            Some("--probe") if !probe => probe = true,
            Some("--muted") if !muted => muted = true,
            Some("--report") if report_path.is_none() => {
                report_path = Some(args.next().ok_or("Missing --report path")?);
            }
            Some(raw) if !raw.starts_with('-') => {
                break destination::parse(raw)
                    .ok_or("Expected an HTTPS URL or HTTP loopback IP URL")?;
            }
            _ => return Err("Invalid MSE arguments".into()),
        }
    };
    if args.next().is_some() {
        return Err("Destination URL must be the last argument".into());
    }

    let report = match (probe, report_path) {
        (true, Some(path)) => Some(open_report(Path::new(&path))?),
        (true, None) => return Err("--probe requires --report".into()),
        (false, Some(_)) => return Err("--report requires --probe".into()),
        (false, None) => None,
    };
    Ok(Args { url, muted, report })
}

fn open_report(path: &Path) -> Result<File, String> {
    if !path.is_absolute()
        || !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("jsonl"))
    {
        return Err("Expected an absolute path ending in .jsonl".into());
    }

    #[cfg(windows)]
    if !ordinary_windows_path(path) {
        return Err("Expected an ordinary drive-absolute Windows report path".into());
    }

    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| format!("Cannot create report: {error}"))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("Cannot inspect report: {error}"))?;
    if !metadata.is_file() {
        return Err("Report must be a regular file".into());
    }
    Ok(file)
}

#[cfg(windows)]
fn ordinary_windows_path(path: &Path) -> bool {
    let Some(raw) = path.to_str() else {
        return false;
    };
    let [drive, b':', b'\\' | b'/', ..] = raw.as_bytes() else {
        return false;
    };
    if !drive.is_ascii_alphabetic() {
        return false;
    }

    raw[3..].split(['\\', '/']).all(|part| {
        if part.is_empty()
            || part.ends_with(['.', ' '])
            || part.contains(|c: char| c.is_control() || "<>:\"|?*".contains(c))
        {
            return false;
        }
        // Device names are reserved even when followed by an extension.
        let stem = part
            .split('.')
            .next()
            .unwrap_or(part)
            .trim_end_matches(' ')
            .to_ascii_uppercase();
        let numbered_device = stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"));
        !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
        ) && !matches!(
            numbered_device,
            Some("0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "http://127.0.0.1:8080/video";

    fn arguments(values: &[&str]) -> Result<Args, String> {
        parse_from(values.iter().copied().map(std::ffi::OsString::from))
    }

    #[test]
    fn probe_and_muting_are_explicit() {
        let direct = arguments(&[URL]).unwrap();
        assert!(!direct.muted && direct.report.is_none());
        assert!(arguments(&["--muted", URL]).unwrap().muted);
        for invalid in [
            &["--probe", URL][..],
            &["--report", "out.jsonl", URL],
            &["--probe", "--report", "out.jsonl", URL],
            &["--muted", "--muted", URL],
            &[URL, "--probe"],
            &["--eval", "alert(1)", URL],
            &["--muted", "https://user@example.com/"],
        ] {
            assert!(arguments(invalid).is_err(), "{invalid:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn rejects_devices_network_paths_and_streams() {
        assert!(ordinary_windows_path(Path::new(
            r"C:\Probe Data\result.jsonl"
        )));
        for path in [
            r"\\server\share\out.jsonl",
            r"\\?\C:\out.jsonl",
            r"C:\out.txt:stream.jsonl",
            r"C:\NUL.jsonl",
            r"C:\com1.jsonl",
            r"C:\..\probe.jsonl",
        ] {
            assert!(!ordinary_windows_path(Path::new(path)), "{path}");
        }
    }
}
