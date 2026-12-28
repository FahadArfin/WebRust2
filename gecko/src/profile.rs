use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf};
use std::ptr;
use std::thread;
use std::time::Duration;

use windows_sys::Win32::Foundation::GENERIC_READ;
use windows_sys::Win32::Storage::FileSystem::{
    FileDispositionInfo, SetFileInformationByHandle, DELETE, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_READ, FILE_SHARE_WRITE,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath, KF_FLAG_DEFAULT};

const ROOT_NAME: &str = "AstraWebRust2GeckoProfiles";
const SLOT_COUNT: usize = 8;
const OWNER_FILE: &str = ".astra-gecko-profile";
const OWNER_CONTENTS: &[u8; 28] = b"astra-webrust2-gecko-slot-1\n";
const FIREFOX_LOCK: &str = "parent.lock";
const MAX_ENTRIES_PER_CLEANUP: usize = 8_192;
const MAX_DIRECTORY_DEPTH: usize = 48;

pub struct Profile {
    slot: Option<Slot>,
    _directory_guards: Vec<File>,
}

struct Slot {
    path: PathBuf,
    _lease: File,
}

impl Profile {
    pub fn create() -> Result<Self, String> {
        Self::create_in(&local_app_data()?)
            .map_err(|error| format!("Couldn't create a temporary Firefox profile: {error}"))
    }

    fn create_in(local_app_data: &Path) -> io::Result<Self> {
        let mut directory_guards = guard_directory_chain(local_app_data)?;
        let root = local_app_data.join(ROOT_NAME);
        match fs::create_dir(&root) {
            Ok(()) => (),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
            Err(error) => return Err(error),
        }
        directory_guards.push(guard_directory(&root)?);

        // The lease is outside the profile so we can retain it throughout removal.
        // Scan all slots to reclaim abandoned profiles, even if a free slot is found early.
        let mut selected = None;
        let mut unavailable = None;
        for index in 0..SLOT_COUNT {
            let path = root.join(format!("profile-{index}"));
            let lease = open_exclusive(&root.join(format!("profile-{index}.lease")));
            match lease.and_then(|lease| {
                remove_owned_profile(&path)?;
                Ok(Slot {
                    path,
                    _lease: lease,
                })
            }) {
                Ok(slot) if selected.is_none() => selected = Some(slot),
                Ok(_) => (),
                Err(error) => unavailable = Some(error),
            }
        }
        let slot = selected.ok_or_else(|| {
            io::Error::other(format!(
                "all {SLOT_COUNT} profile slots are unavailable ({})",
                unavailable.map_or_else(|| "unknown error".to_owned(), |error| error.to_string())
            ))
        })?;

        fs::create_dir(&slot.path)?;
        let directory = open_directory(&slot.path, GENERIC_READ | DELETE)?;
        let marker_path = slot.path.join(OWNER_FILE);
        if let Err(error) = write_owner_marker(&marker_path) {
            let _ = delete_open_directory(&directory);
            return Err(error);
        }
        drop(directory);
        Ok(Self {
            slot: Some(slot),
            _directory_guards: directory_guards,
        })
    }

    pub fn path(&self) -> &Path {
        &self.slot.as_ref().expect("open profile has a slot").path
    }

    pub fn close(mut self) -> Result<(), String> {
        self.cleanup()
            .map_err(|error| format!("Couldn't remove the temporary Firefox profile: {error}"))
    }

    fn cleanup(&mut self) -> io::Result<()> {
        let Some(slot) = self.slot.take() else {
            return Ok(());
        };
        for delay in [40, 80, 160] {
            if remove_owned_profile(&slot.path).is_ok() {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(delay));
        }
        remove_owned_profile(&slot.path)
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        let _ = self.cleanup();
    }
}

fn local_app_data() -> Result<PathBuf, String> {
    let mut path = ptr::null_mut();
    // The shell returns a NUL-terminated string allocated with CoTaskMemAlloc.
    let result = unsafe {
        SHGetKnownFolderPath(
            &FOLDERID_LocalAppData,
            KF_FLAG_DEFAULT as u32,
            ptr::null_mut(),
            &mut path,
        )
    };
    if result < 0 || path.is_null() {
        unsafe { CoTaskMemFree(path.cast()) };
        return Err(format!("Couldn't resolve Local AppData ({result:#010x})"));
    }
    let folder = unsafe {
        let len = (0..).take_while(|&offset| *path.add(offset) != 0).count();
        let folder = std::ffi::OsString::from_wide(std::slice::from_raw_parts(path, len));
        CoTaskMemFree(path.cast());
        PathBuf::from(folder)
    };
    Ok(folder)
}

fn guard_directory_chain(path: &Path) -> io::Result<Vec<File>> {
    if !path.is_absolute() {
        return Err(io::Error::other("Local AppData path must be absolute"));
    }

    let mut guards = Vec::new();
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component.as_os_str());
        match component {
            Component::Prefix(_) | Component::RootDir => (),
            Component::Normal(_) => guards.push(guard_directory(&current)?),
            _ => return Err(io::Error::other("unexpected Local AppData path component")),
        }
    }
    Ok(guards)
}

fn guard_directory(path: &Path) -> io::Result<File> {
    open_directory(path, GENERIC_READ)
}

fn open_directory(path: &Path, access: u32) -> io::Result<File> {
    // Denying delete sharing pins each ancestor while its descendants are accessed by path.
    let directory = OpenOptions::new()
        .access_mode(access)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let metadata = directory.metadata()?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::other("expected an ordinary profile directory"));
    }
    Ok(directory)
}

fn open_exclusive(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    require_normal_file(&file)?;
    Ok(file)
}

fn require_normal_file(file: &File) -> io::Result<()> {
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::other(
            "expected an ordinary profile lock or marker file",
        ));
    }
    Ok(())
}

fn write_owner_marker(path: &Path) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    if let Err(error) = file.write_all(OWNER_CONTENTS) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}

fn delete_open_directory(directory: &File) -> io::Result<()> {
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    // The handle identifies the directory we inspected and carries DELETE access.
    let deleted = unsafe {
        SetFileInformationByHandle(
            directory.as_raw_handle(),
            FileDispositionInfo,
            ptr::from_ref(&disposition).cast(),
            std::mem::size_of_val(&disposition) as u32,
        )
    };
    if deleted == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn remove_owned_profile(path: &Path) -> io::Result<()> {
    let directory = match open_directory(path, GENERIC_READ | DELETE) {
        Ok(directory) => directory,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };

    let marker_path = path.join(OWNER_FILE);
    let mut marker = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&marker_path)?;
    require_normal_file(&marker)?;
    let mut contents = [0; OWNER_CONTENTS.len()];
    marker.read_exact(&mut contents)?;
    if &contents != OWNER_CONTENTS || marker.read(&mut [0])? != 0 {
        return Err(io::Error::other("profile ownership marker is invalid"));
    }

    // Firefox may still be exiting after an interrupted launcher. Holding its lock
    // also prevents a new Firefox process from using the directory during cleanup.
    let firefox_lock_path = path.join(FIREFOX_LOCK);
    let firefox_lock = open_exclusive(&firefox_lock_path)?;
    let mut remaining = MAX_ENTRIES_PER_CLEANUP;
    clear_directory(path, 0, &mut remaining)?;
    drop(firefox_lock);
    fs::remove_file(firefox_lock_path)?;
    drop(marker);
    fs::remove_file(&marker_path)?;
    if let Err(error) = delete_open_directory(&directory) {
        // Keep a failed removal eligible for a retry while the directory is still pinned.
        let _ = write_owner_marker(&marker_path);
        return Err(error);
    }
    Ok(())
}

fn clear_directory(path: &Path, depth: usize, remaining: &mut usize) -> io::Result<()> {
    if depth == MAX_DIRECTORY_DEPTH {
        return Err(io::Error::other("profile directory depth limit reached"));
    }
    for entry in fs::read_dir(path)? {
        if *remaining == 0 {
            return Err(io::Error::other("profile cleanup entry limit reached"));
        }
        *remaining -= 1;
        let entry = entry?;
        if depth == 0
            && entry.file_name().to_str().is_some_and(|name| {
                name.eq_ignore_ascii_case(OWNER_FILE) || name.eq_ignore_ascii_case(FIREFOX_LOCK)
            })
        {
            continue;
        }

        let child = entry.path();
        let metadata = entry.metadata()?;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::other(
                "unexpected reparse point in the Firefox profile",
            ));
        }
        if metadata.is_dir() {
            let directory = open_directory(&child, GENERIC_READ | DELETE)?;
            clear_directory(&child, depth + 1, remaining)?;
            delete_open_directory(&directory)?;
        } else {
            fs::remove_file(child)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct TestRoot(PathBuf);

    impl TestRoot {
        fn create() -> Self {
            static NEXT_ROOT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "astra-gecko-profile-test-{}-{}",
                std::process::id(),
                NEXT_ROOT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn simultaneous_profiles_are_isolated_and_cleaned() {
        let root = TestRoot::create();
        let first = Profile::create_in(&root.0).unwrap();
        let first_path = first.path().to_owned();
        let second = Profile::create_in(&root.0).unwrap();
        let second_path = second.path().to_owned();
        assert_ne!(first_path, second_path);
        let nested = first_path.join("storage");
        fs::create_dir(&nested).unwrap();
        fs::write(nested.join("data"), b"temporary").unwrap();
        first.close().unwrap();
        assert!(!first_path.exists());
        assert!(second_path.is_dir());
        drop(second);
        assert!(!second_path.exists());
    }

    #[test]
    fn profile_reclamation_requires_ownership_and_an_idle_firefox_lock() {
        let root = TestRoot::create();
        let profile_path = root.0.join("old-profile");
        fs::create_dir(&profile_path).unwrap();
        let data = profile_path.join("data");
        fs::write(&data, b"keep").unwrap();
        assert!(remove_owned_profile(&profile_path).is_err());
        assert!(data.is_file());

        fs::write(profile_path.join(OWNER_FILE), OWNER_CONTENTS).unwrap();
        let lock = open_exclusive(&profile_path.join(FIREFOX_LOCK)).unwrap();
        assert!(remove_owned_profile(&profile_path).is_err());
        assert!(data.is_file());

        drop(lock);
        remove_owned_profile(&profile_path).unwrap();
        assert!(!profile_path.exists());
    }
}
