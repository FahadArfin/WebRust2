use std::{
    ffi::OsString,
    fs::File,
    path::{Path, PathBuf},
};
use webrust2_media::Player;

const REPORT_PATH_ERROR: &str = "Use an absolute local Windows path ending in .jsonl.";

pub struct Options {
    pub website: String,
    pub muted: bool,
    pub report: Option<PathBuf>,
}

pub fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Options, String> {
    let mut website = None;
    let mut muted = false;
    let mut probe = false;
    let mut report = None;

    while let Some(arg) = args.next() {
        let arg = arg
            .to_str()
            .ok_or("Arguments must contain valid Unicode.")?;
        match arg {
            "--muted" if !muted => muted = true,
            "--probe" if !probe => probe = true,
            "--report" if report.is_none() => {
                let path = PathBuf::from(args.next().ok_or(REPORT_PATH_ERROR)?);
                report_drive(&path).ok_or(REPORT_PATH_ERROR)?;
                report = Some(path);
            }
            flag if flag.starts_with('-') => return Err("Unknown or repeated option.".into()),
            url if website.is_none() => {
                website = Some(
                    Player::parse(url)
                        .ok_or("Use a supported public HTTPS media URL.")?
                        .website(),
                );
            }
            _ => return Err("Supply exactly one public media URL.".into()),
        }
    }

    if probe && (!muted || report.is_none()) {
        return Err("The probe requires --muted and --report.".into());
    }
    if report.is_some() && !probe {
        return Err("A report requires --probe.".into());
    }
    Ok(Options {
        website: website.ok_or("Supply exactly one public media URL.")?,
        muted,
        report,
    })
}

fn report_drive(path: &Path) -> Option<u8> {
    let path = path.to_str()?;
    let [drive, b':', b'\\' | b'/', ..] = path.as_bytes() else {
        return None;
    };
    if !drive.is_ascii_alphabetic() {
        return None;
    }

    // Path::components normalizes away some dot components before we can reject them.
    let mut components = path[3..].split(['\\', '/']);
    let file = components.next_back()?;
    let (stem, extension) = file.rsplit_once('.')?;
    if stem.is_empty()
        || !extension.eq_ignore_ascii_case("jsonl")
        || !valid_component(file)
        || !components.all(valid_component)
    {
        return None;
    }
    Some(drive.to_ascii_uppercase())
}

fn valid_component(part: &str) -> bool {
    if part.is_empty()
        || part.ends_with(['.', ' '])
        || part
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        return false;
    }

    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ');
    let stem = stem.to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return false;
    }
    !matches!(
        stem.strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT")),
        Some("0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
    )
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub fn create_report(path: &Path) -> Result<File, String> {
    use std::{
        fs::{self, OpenOptions},
        os::windows::fs::MetadataExt,
    };

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    const PARENT_ERROR: &str =
        "The report needs an existing, local directory without reparse points.";
    const CREATE_ERROR: &str = "Could not create a new regular report file.";

    let drive = report_drive(path).ok_or(REPORT_PATH_ERROR)?;
    if !local_drive(drive) {
        return Err(REPORT_PATH_ERROR.into());
    }
    let parent = path.parent().ok_or(REPORT_PATH_ERROR)?;
    let filename = path.file_name().ok_or(REPORT_PATH_ERROR)?;

    // Inspect the drive root first so a nested reparse point is rejected before it is followed.
    let ancestors: Vec<_> = parent.ancestors().collect();
    for ancestor in ancestors.into_iter().rev() {
        let info = fs::symlink_metadata(ancestor).map_err(|_| PARENT_ERROR)?;
        if !info.is_dir() || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(PARENT_ERROR.into());
        }
    }

    // The resolved drive check also covers drive-letter aliases.
    let resolved_parent = fs::canonicalize(parent).map_err(|_| PARENT_ERROR)?;
    let resolved_drive = match resolved_parent.components().next() {
        Some(std::path::Component::Prefix(prefix)) => match prefix.kind() {
            std::path::Prefix::VerbatimDisk(drive) | std::path::Prefix::Disk(drive) => drive,
            _ => return Err(PARENT_ERROR.into()),
        },
        _ => return Err(PARENT_ERROR.into()),
    };
    if !local_drive(resolved_drive) {
        return Err(PARENT_ERROR.into());
    }

    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(resolved_parent.join(filename))
        .map_err(|_| CREATE_ERROR)?;
    if !file.metadata().map_err(|_| CREATE_ERROR)?.is_file() {
        return Err(CREATE_ERROR.into());
    }
    Ok(file)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn local_drive(drive: u8) -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDriveTypeW(root_path: *const u16) -> u32;
    }

    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;
    const DRIVE_RAMDISK: u32 = 6;
    let root = [u16::from(drive), u16::from(b':'), u16::from(b'\\'), 0];
    // SAFETY: root is a null-terminated UTF-16 drive root and remains valid for the call.
    matches!(
        unsafe { GetDriveTypeW(root.as_ptr()) },
        DRIVE_REMOVABLE | DRIVE_FIXED | DRIVE_RAMDISK
    )
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
pub fn create_report(_: &Path) -> Result<File, String> {
    Err("Reports are supported on Windows x64.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://youtu.be/aB_0z-4Kp2Q";
    const REPORT: &str = r"C:\reports\playback.jsonl";

    fn options(args: &[&str]) -> Result<Options, String> {
        parse(args.iter().copied().map(OsString::from))
    }

    #[test]
    fn canonicalizes_the_url_and_accepts_flags_in_any_order() {
        let normal = options(&[URL]).unwrap();
        assert_eq!(
            normal.website,
            "https://www.youtube.com/watch?v=aB_0z-4Kp2Q"
        );
        assert!(!normal.muted);
        assert!(normal.report.is_none());

        let probe = options(&["--report", REPORT, "--probe", URL, "--muted"]).unwrap();
        assert_eq!(probe.website, normal.website);
        assert!(probe.muted);
        assert_eq!(probe.report.as_deref(), Some(Path::new(REPORT)));
        assert!(options(&[URL, "--muted"]).unwrap().muted);
    }

    #[test]
    fn rejects_unsupported_arguments_without_echoing_them() {
        for args in [
            &[URL, "--probe"][..],
            &[URL, "--muted", "--probe"],
            &[URL, "--probe", "--report", REPORT],
            &[URL, "--muted", "--report", REPORT],
            &[URL, "--muted", "--muted"],
            &[URL, "--muted", "--probe", "--probe", "--report", REPORT],
            &[
                URL, "--muted", "--probe", "--report", REPORT, "--report", REPORT,
            ],
            &[URL, "--private-secret"],
            &["https://twitch.tv/channel?token=private-secret"],
            &[URL, URL],
            &[],
        ] {
            let Some(error) = options(args).err() else {
                panic!("Accepted invalid arguments");
            };
            assert!(!error.contains("private-secret"));
        }
    }

    #[test]
    fn rejects_windows_path_aliases() {
        for valid in [REPORT, r"C:\playback.jsonl", "d:/reports/Play Back.JSONL"] {
            assert!(report_drive(Path::new(valid)).is_some(), "{valid}");
        }
        for invalid in [
            "report.jsonl",
            "C:report.jsonl",
            r"\report.jsonl",
            r"\\server\share\report.jsonl",
            r"\\?\C:\reports\report.jsonl",
            r"\\.\C:\reports\report.jsonl",
            r"C:\reports\..\report.jsonl",
            r"C:\reports\.\report.jsonl",
            r"C:\reports\report.jsonl:stream",
            r"C:\reports\other:report.jsonl",
            r"C:\reports\AUX .jsonl",
            r"C:\reports\COM¹.jsonl",
            r"C:\reports\LPT9.data.jsonl",
            r"C:\PRN\report.jsonl",
            r"C:\reports\report.jsonl.",
            r"C:\reports\report.jsonl\",
            r"C:\reports\report.txt",
        ] {
            assert!(report_drive(Path::new(invalid)).is_none(), "{invalid}");
        }
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn writes_only_new_files() {
        use std::{
            io::Write,
            time::{SystemTime, UNIX_EPOCH},
        };

        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "webrust2-gecko-report-{}-{id}.jsonl",
            std::process::id()
        ));
        let mut report = create_report(&path).unwrap();
        report.write_all(b"{}\n").unwrap();
        drop(report);
        assert!(create_report(&path).is_err());
        let contents = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(contents, b"{}\n");
    }
}
