use std::env;
use std::io;
use std::mem::size_of;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::{ChildExt, CommandExt};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::ptr::{null, null_mut};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicAccountingInformation,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    TerminateJobObject, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::{ResumeThread, WaitForSingleObject, CREATE_SUSPENDED};

const TREE_EXIT_TIMEOUT: Duration = Duration::from_secs(3);
const TREE_EXIT_POLL_INTERVAL: Duration = Duration::from_millis(20);

// Preserve Windows user and system directories while discarding Mozilla, debugger,
// sandbox, proxy, and general program search path overrides from the parent.
const WINDOWS_ENVIRONMENT: &[&str] = &[
    "ALLUSERSPROFILE",
    "APPDATA",
    "HOMEDRIVE",
    "HOMEPATH",
    "LOCALAPPDATA",
    "ProgramData",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramW6432",
    "PUBLIC",
    "SystemDrive",
    "SystemRoot",
    "TEMP",
    "TMP",
    "USERDOMAIN",
    "USERNAME",
    "USERPROFILE",
    "windir",
];

pub struct Session {
    job: OwnedHandle,
    child: Child,
}

impl Session {
    pub fn launch(command: &mut Command) -> Result<Self, String> {
        let job = create_job()?;
        command
            .env_clear()
            .envs(
                WINDOWS_ENVIRONMENT
                    .iter()
                    .filter_map(|&name| env::var_os(name).map(|value| (name, value))),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_SUSPENDED);
        let mut child = command
            .spawn()
            .map_err(|error| format!("Could not start Firefox suspended ({error})"))?;

        // SAFETY: Both handles remain open, and the child has not run its first thread.
        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
            let error = io::Error::last_os_error();
            let termination = child.kill();
            // SAFETY: The suspended child's process handle remains open through this wait.
            let exited = unsafe {
                WaitForSingleObject(child.as_raw_handle(), TREE_EXIT_TIMEOUT.as_millis() as u32)
            } == WAIT_OBJECT_0;
            let mut message = format!("Could not contain Firefox in its Windows job ({error})");
            if !exited {
                message.push_str(". Could not confirm the suspended process exited");
                if let Err(error) = termination {
                    message.push_str(&format!(" ({error})"));
                }
            }
            return Err(message);
        }

        let session = Self { job, child };
        // SAFETY: The handle is borrowed from the child. Job membership is established.
        let suspend_count =
            unsafe { ResumeThread(session.child.main_thread_handle().as_raw_handle()) };
        match suspend_count {
            1 => Ok(session),
            u32::MAX => Err(last_error("Could not resume Firefox")),
            _ => Err("Firefox had an unexpected initial thread suspend count".to_owned()),
        }
    }

    pub fn try_wait(&mut self) -> Result<Option<ExitStatus>, String> {
        self.child
            .try_wait()
            .map_err(|error| format!("Could not check Firefox exit status ({error})"))
    }

    pub fn wait(&mut self) -> Result<ExitStatus, String> {
        self.child
            .wait()
            .map_err(|error| format!("Could not wait for Firefox to exit ({error})"))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: The job handle remains open throughout termination and accounting.
        // Closing the last handle also requests termination if the explicit call fails.
        unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) };
        let deadline = Instant::now() + TREE_EXIT_TIMEOUT;
        loop {
            let mut accounting = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
            // SAFETY: The output buffer matches the selected information class.
            let queried = unsafe {
                QueryInformationJobObject(
                    self.job.as_raw_handle(),
                    JobObjectBasicAccountingInformation,
                    (&mut accounting as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                    size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                    null_mut(),
                )
            };
            if queried == 0 || accounting.ActiveProcesses == 0 {
                return;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return;
            }
            thread::sleep(TREE_EXIT_POLL_INTERVAL.min(remaining));
        }
    }
}

fn create_job() -> Result<OwnedHandle, String> {
    // SAFETY: Null optional parameters create an unnamed, non-inheritable job.
    let handle = unsafe { CreateJobObjectW(null(), null()) };
    if handle.is_null() {
        return Err(last_error("Could not create a Windows job for Firefox"));
    }
    // SAFETY: CreateJobObjectW returned a new handle owned by this process.
    let job = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: The input buffer matches the selected information class and remains live.
    let configured = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if configured == 0 {
        return Err(last_error("Could not configure Firefox job cleanup"));
    }
    Ok(job)
}

fn last_error(message: &str) -> String {
    format!("{message} ({})", io::Error::last_os_error())
}
