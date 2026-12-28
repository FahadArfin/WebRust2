use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::mem::size_of;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr::null_mut;

use windows_sys::core::PCSTR;
use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::Cryptography::{
    szOID_COMMON_NAME, szOID_ORGANIZATION_NAME, CertGetNameStringW, CERT_CONTEXT,
    CERT_NAME_ATTR_TYPE,
};
use windows_sys::Win32::Security::WinTrust::{
    WTHelperGetProvCertFromChain, WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData,
    WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0,
    WINTRUST_FILE_INFO, WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE, WTD_DISABLE_MD2_MD4,
    WTD_REVOCATION_CHECK_NONE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY,
    WTD_UI_NONE,
};
use windows_sys::Win32::Storage::FileSystem::{
    GetFinalPathNameByHandleW, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_NAME_NORMALIZED, FILE_SHARE_READ, VOLUME_NAME_DOS,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{
    FOLDERID_ProgramFilesX64, SHGetKnownFolderPath, KF_FLAG_DEFAULT_PATH,
};

const FIREFOX_DIRECTORY: &str = "Mozilla Firefox";
const FIREFOX_EXECUTABLE: &str = "firefox.exe";

/// Find the standard, machine-wide installation of Mozilla-signed Firefox x64.
pub fn locate() -> Result<PathBuf, String> {
    let program_files = program_files_x64()?;
    let resolved_root = fs::canonicalize(&program_files)
        .map_err(|error| format!("Could not resolve Windows Program Files: {error}"))?;
    if !matches!(
        resolved_root.components().next(),
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::VerbatimDisk(_))
    ) {
        return Err("Windows Program Files did not resolve to a local drive.".into());
    }

    let directory = program_files.join(FIREFOX_DIRECTORY);
    require_direct_directory(&directory)?;
    let path = directory.join(FIREFOX_EXECUTABLE);
    let mut executable = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&path)
        .map_err(|error| format!("Could not open Firefox at {}: {error}", path.display()))?;
    let metadata = executable
        .metadata()
        .map_err(|error| format!("Could not inspect the Firefox executable: {error}"))?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err("Firefox must be a regular executable file in Windows Program Files.".into());
    }

    // Resolve the open file itself. Checking the string before opening would
    // miss a redirect in the directory path.
    let resolved_file = final_file_path(&executable)
        .map_err(|error| format!("Could not resolve the opened Firefox executable: {error}"))?;
    if !installed_firefox_path(&resolved_root, &resolved_file) {
        return Err("Firefox resolved outside its standard Windows Program Files location.".into());
    }

    let is_x64 = is_amd64_image(&mut executable)
        .map_err(|error| format!("Could not read the Firefox executable header: {error}"))?;
    if !is_x64 {
        return Err("The installed Firefox executable is not a Windows x64 application.".into());
    }
    executable
        .rewind()
        .map_err(|error| format!("Could not rewind the Firefox executable: {error}"))?;
    verify_mozilla_signature(&path, &executable)?;
    Ok(path)
}

fn program_files_x64() -> Result<PathBuf, String> {
    let mut raw_path = null_mut();
    // The fixed x64 Known Folder API gives us the Windows-defined default path.
    let status = unsafe {
        SHGetKnownFolderPath(
            &FOLDERID_ProgramFilesX64,
            KF_FLAG_DEFAULT_PATH as u32,
            null_mut(),
            &mut raw_path,
        )
    };
    let result = if status < 0 || raw_path.is_null() {
        Err(format!(
            "Windows did not provide its Program Files x64 folder (0x{:08X}).",
            status as u32
        ))
    } else {
        // The API returns a terminated UTF-16 string owned by the caller.
        let path = unsafe {
            let mut length = 0;
            while *raw_path.add(length) != 0 {
                length += 1;
            }
            OsString::from_wide(std::slice::from_raw_parts(raw_path, length))
        };
        Ok(PathBuf::from(path))
    };
    unsafe { CoTaskMemFree(raw_path.cast()) };
    let path = result?;
    if !path.is_absolute() {
        return Err("Windows Program Files is not an absolute path.".into());
    }
    require_direct_directory(&path)?;
    Ok(path)
}

fn require_direct_directory(path: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("Could not inspect {}: {error}", path.display()))?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(format!(
            "Firefox discovery requires a regular directory at {}.",
            path.display()
        ));
    }
    Ok(())
}

fn final_file_path(executable: &File) -> io::Result<PathBuf> {
    let flags = FILE_NAME_NORMALIZED | VOLUME_NAME_DOS;
    let handle = executable.as_raw_handle();
    // A zero-length buffer asks for the size including the terminator.
    let capacity = unsafe { GetFinalPathNameByHandleW(handle, null_mut(), 0, flags) };
    if capacity == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![0; capacity as usize];
    let length = unsafe { GetFinalPathNameByHandleW(handle, buffer.as_mut_ptr(), capacity, flags) };
    if length == 0 {
        return Err(io::Error::last_os_error());
    }
    if length >= capacity {
        return Err(io::Error::other(
            "The opened Firefox path changed during discovery",
        ));
    }
    buffer.truncate(length as usize);
    Ok(PathBuf::from(OsString::from_wide(&buffer)))
}

fn installed_firefox_path(program_files: &Path, executable: &Path) -> bool {
    let Some(directory) = executable.parent() else {
        return false;
    };
    directory.parent() == Some(program_files)
        && directory
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case(OsStr::new(FIREFOX_DIRECTORY)))
        && executable
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case(OsStr::new(FIREFOX_EXECUTABLE)))
}

fn is_amd64_image(executable: &mut (impl Read + Seek)) -> io::Result<bool> {
    const DOS_HEADER_SIZE: usize = 64;
    const PE_OFFSET_FIELD: usize = 60;
    const IMAGE_FILE_MACHINE_AMD64: u16 = 0x8664;
    const IMAGE_FILE_EXECUTABLE_IMAGE: u16 = 0x0002;
    const IMAGE_FILE_DLL: u16 = 0x2000;
    const PE32_PLUS_MAGIC: u16 = 0x020B;

    let mut dos = [0; DOS_HEADER_SIZE];
    executable.read_exact(&mut dos)?;
    if &dos[..2] != b"MZ" {
        return Ok(false);
    }
    let offset = u32::from_le_bytes([
        dos[PE_OFFSET_FIELD],
        dos[PE_OFFSET_FIELD + 1],
        dos[PE_OFFSET_FIELD + 2],
        dos[PE_OFFSET_FIELD + 3],
    ]);
    if offset < DOS_HEADER_SIZE as u32 {
        return Ok(false);
    }
    executable.seek(SeekFrom::Start(offset.into()))?;
    let mut header = [0; 26]; // PE signature, COFF header, optional-header magic.
    executable.read_exact(&mut header)?;
    let machine = u16::from_le_bytes([header[4], header[5]]);
    let optional_header_size = u16::from_le_bytes([header[20], header[21]]);
    let characteristics = u16::from_le_bytes([header[22], header[23]]);
    let magic = u16::from_le_bytes([header[24], header[25]]);
    Ok(&header[..4] == b"PE\0\0"
        && machine == IMAGE_FILE_MACHINE_AMD64
        && optional_header_size >= size_of::<u16>() as u16
        && characteristics & (IMAGE_FILE_EXECUTABLE_IMAGE | IMAGE_FILE_DLL)
            == IMAGE_FILE_EXECUTABLE_IMAGE
        && magic == PE32_PLUS_MAGIC)
}

fn verify_mozilla_signature(path: &Path, executable: &File) -> Result<(), String> {
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut file_info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: path.as_ptr(),
        hFile: executable.as_raw_handle(),
        pgKnownSubject: null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 {
            pFile: &mut file_info,
        },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE | WTD_DISABLE_MD2_MD4,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // Verify the same open handle used for the path and PE checks. Keep the
    // borrowed signer and certificate inside the lifetime of the trust state.
    let status = unsafe {
        WinVerifyTrust(
            INVALID_HANDLE_VALUE,
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        )
    };
    let publisher_matches = status == 0 && verified_publisher_is_mozilla(data.hWVTStateData);
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    unsafe {
        WinVerifyTrust(
            INVALID_HANDLE_VALUE,
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        )
    };

    if status != 0 {
        return Err(format!(
            "Windows could not validate the Firefox Authenticode signature (0x{:08X}).",
            status as u32
        ));
    }
    if !publisher_matches {
        return Err("The Firefox Authenticode signer is not Mozilla Corporation.".into());
    }
    Ok(())
}

fn verified_publisher_is_mozilla(state: HANDLE) -> bool {
    if state.is_null() {
        return false;
    }
    // Only inspect the verified signing certificate, never the timestamp
    // countersigner or an intermediate certificate.
    unsafe {
        let provider = WTHelperProvDataFromStateData(state);
        if provider.is_null() {
            return false;
        }
        let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0);
        if signer.is_null() || (*signer).dwError != 0 {
            return false;
        }
        let leaf = WTHelperGetProvCertFromChain(signer, 0);
        if leaf.is_null() || (*leaf).pCert.is_null() {
            return false;
        }
        subject_attribute_is_mozilla((*leaf).pCert, szOID_ORGANIZATION_NAME)
            && subject_attribute_is_mozilla((*leaf).pCert, szOID_COMMON_NAME)
    }
}

unsafe fn subject_attribute_is_mozilla(certificate: *const CERT_CONTEXT, oid: PCSTR) -> bool {
    let expected: Vec<u16> = "Mozilla Corporation".encode_utf16().chain([0]).collect();
    // Query the full size first so a longer subject can never match by truncation.
    let count = unsafe {
        CertGetNameStringW(
            certificate,
            CERT_NAME_ATTR_TYPE,
            0,
            oid.cast(),
            null_mut(),
            0,
        )
    };
    if count as usize != expected.len() {
        return false;
    }
    let mut subject = vec![0; count as usize];
    let actual = unsafe {
        CertGetNameStringW(
            certificate,
            CERT_NAME_ATTR_TYPE,
            0,
            oid.cast(),
            subject.as_mut_ptr(),
            count,
        )
    };
    actual == count && subject == expected
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn image(machine: u16, characteristics: u16) -> Cursor<Vec<u8>> {
        let mut bytes = vec![0; 90];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[60..64].copy_from_slice(&64u32.to_le_bytes());
        bytes[64..68].copy_from_slice(b"PE\0\0");
        bytes[68..70].copy_from_slice(&machine.to_le_bytes());
        bytes[84..86].copy_from_slice(&240u16.to_le_bytes());
        bytes[86..88].copy_from_slice(&characteristics.to_le_bytes());
        bytes[88..90].copy_from_slice(&0x020Bu16.to_le_bytes());
        Cursor::new(bytes)
    }

    #[test]
    fn requires_amd64_executable_image() {
        assert!(is_amd64_image(&mut image(0x8664, 0x0002)).unwrap());
        assert!(!is_amd64_image(&mut image(0x014c, 0x0002)).unwrap());
        assert!(!is_amd64_image(&mut image(0xaa64, 0x0002)).unwrap());
        assert!(!is_amd64_image(&mut image(0x8664, 0x2002)).unwrap());
        assert!(is_amd64_image(&mut Cursor::new([0u8; 8])).is_err());
    }

    #[test]
    fn requires_exact_install_location() {
        let root = Path::new(r"\\?\C:\Program Files");
        assert!(installed_firefox_path(
            root,
            &root.join(r"Mozilla Firefox\FIREFOX.EXE")
        ));
        assert!(!installed_firefox_path(
            root,
            &root.join(r"Other\Mozilla Firefox\firefox.exe")
        ));
        assert!(!installed_firefox_path(
            root,
            Path::new(r"\\?\C:\Program Files (x86)\Mozilla Firefox\firefox.exe")
        ));
    }
}
