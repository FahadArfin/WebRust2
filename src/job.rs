use std::io;
use std::mem::size_of;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::{Command, ExitStatus};
use std::ptr;

use windows_sys::Win32::Foundation::{ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::{
    GetProcessIdOfThread, OpenThread, ResumeThread, CREATE_SUSPENDED,
    THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
};

pub fn run(command: &mut Command) -> io::Result<ExitStatus> {
    let job = create_job()?;
    let mut child = command.creation_flags(CREATE_SUSPENDED).spawn()?;

    // SAFETY: Both handles stay valid for this call. The child is still suspended.
    if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
        let error = io::Error::last_os_error();
        // Assignment failed, so closing the job cannot clean up this child.
        child.kill()?;
        child.wait()?;
        return Err(error);
    }

    resume_primary_thread(child.id())?;
    // Keeping the job open through wait supervises the child's descendants too.
    child.wait()
}

fn create_job() -> io::Result<OwnedHandle> {
    // SAFETY: Null pointers request an unnamed job with a non-inheritable handle.
    let handle = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: The successful call returned a new, owned handle.
    let job = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: The job handle is valid and the buffer type and size match the class.
    let configured = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            ptr::from_ref(&limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if configured == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(job)
}

fn resume_primary_thread(process_id: u32) -> io::Result<()> {
    let thread_id = primary_thread_id(process_id)?;
    // SAFETY: OpenThread accepts a thread ID and returns a new handle or null.
    let handle = unsafe {
        OpenThread(
            THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION,
            0,
            thread_id,
        )
    };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: The successful call returned a new, owned handle.
    let thread = unsafe { OwnedHandle::from_raw_handle(handle) };
    // SAFETY: The retained thread handle has query access.
    let owner = unsafe { GetProcessIdOfThread(thread.as_raw_handle()) };
    if owner == 0 {
        return Err(io::Error::last_os_error());
    }
    if owner != process_id {
        return Err(io::Error::other("Servo primary thread changed ownership"));
    }

    // SAFETY: The handle belongs to the suspended child and has resume access.
    match unsafe { ResumeThread(thread.as_raw_handle()) } {
        1 => Ok(()),
        u32::MAX => Err(io::Error::last_os_error()),
        _ => Err(io::Error::other(
            "Unexpected Servo primary thread suspension count",
        )),
    }
}

fn primary_thread_id(process_id: u32) -> io::Result<u32> {
    // SAFETY: A thread-only Toolhelp snapshot ignores the process ID argument.
    let handle = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: The successful call returned a new, owned handle.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(handle) };
    let entry_size = size_of::<THREADENTRY32>() as u32;
    let mut entry = THREADENTRY32 {
        dwSize: entry_size,
        ..Default::default()
    };
    let mut thread_id = None;

    // std::process does not expose the primary thread handle. Require exactly
    // one thread belonging to the child created with CREATE_SUSPENDED.
    // SAFETY: The snapshot contains thread entries and entry is sized for Win32.
    let mut found = unsafe { Thread32First(snapshot.as_raw_handle(), &mut entry) };
    while found != 0 {
        if entry.dwSize >= entry_size
            && entry.th32OwnerProcessID == process_id
            && thread_id.replace(entry.th32ThreadID).is_some()
        {
            return Err(io::Error::other(
                "Suspended Servo child has multiple threads",
            ));
        }
        entry.dwSize = entry_size;
        // SAFETY: The snapshot and sized entry remain valid for enumeration.
        found = unsafe { Thread32Next(snapshot.as_raw_handle(), &mut entry) };
    }

    let error = io::Error::last_os_error();
    if error.raw_os_error() != Some(ERROR_NO_MORE_FILES as i32) {
        return Err(error);
    }
    thread_id.ok_or_else(|| io::Error::other("Could not find suspended Servo primary thread"))
}
