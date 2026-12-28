"""Launch the MSE host and contain its descendants for a test run."""

from contextlib import ExitStack, contextmanager, suppress
import ctypes as C
from ctypes import wintypes as W
import os
from pathlib import Path
import signal
import subprocess
from typing import BinaryIO, Iterator, Protocol
from uuid import uuid4


class HostProcess(Protocol):
    def poll(self) -> int | None: ...


@contextmanager
def launch(
    exe: Path, url: str, log: BinaryIO, isolated_desktop: bool = False
) -> Iterator[HostProcess]:
    """Open the test URL in the host and terminate its process tree on exit."""
    command = [str(exe.resolve()), url]
    log.flush()
    if os.name == "nt":
        with _launch_windows(command, log, isolated_desktop) as process:
            yield process
        return
    if isolated_desktop:
        raise OSError("An isolated desktop is supported only on Windows.")

    process = subprocess.Popen(
        command,
        stdin=subprocess.DEVNULL,
        stdout=log,
        stderr=subprocess.STDOUT,
        start_new_session=True,
    )
    try:
        yield process
    finally:
        # Descendants can still be running after the host itself exits.
        with suppress(ProcessLookupError):
            os.killpg(process.pid, signal.SIGKILL)
        process.wait()


class _BasicJobLimits(C.Structure):
    _fields_ = [
        ("per_process_user_time_limit", C.c_int64),
        ("per_job_user_time_limit", C.c_int64),
        ("limit_flags", W.DWORD),
        ("minimum_working_set_size", C.c_size_t),
        ("maximum_working_set_size", C.c_size_t),
        ("active_process_limit", W.DWORD),
        ("affinity", C.c_size_t),
        ("priority_class", W.DWORD),
        ("scheduling_class", W.DWORD),
    ]


class _JobLimits(C.Structure):
    _fields_ = [
        ("basic", _BasicJobLimits),
        ("io_counters", C.c_uint64 * 6),
        ("process_memory_limit", C.c_size_t),
        ("job_memory_limit", C.c_size_t),
        ("peak_process_memory_used", C.c_size_t),
        ("peak_job_memory_used", C.c_size_t),
    ]


class _StartupInfo(C.Structure):
    _fields_ = [
        ("size", W.DWORD),
        ("reserved", W.LPWSTR),
        ("desktop", W.LPWSTR),
        ("title", W.LPWSTR),
        ("x", W.DWORD),
        ("y", W.DWORD),
        ("x_size", W.DWORD),
        ("y_size", W.DWORD),
        ("x_count_chars", W.DWORD),
        ("y_count_chars", W.DWORD),
        ("fill_attribute", W.DWORD),
        ("flags", W.DWORD),
        ("show_window", W.WORD),
        ("reserved_size", W.WORD),
        ("reserved_data", C.c_void_p),
        ("stdin", W.HANDLE),
        ("stdout", W.HANDLE),
        ("stderr", W.HANDLE),
    ]


class _StartupInfoEx(C.Structure):
    _fields_ = [("startup", _StartupInfo), ("attributes", C.c_void_p)]


class _ProcessInformation(C.Structure):
    _fields_ = [
        ("process", W.HANDLE),
        ("thread", W.HANDLE),
        ("process_id", W.DWORD),
        ("thread_id", W.DWORD),
    ]


_JOB_OBJECT_EXTENDED_LIMIT_INFORMATION = 9
_JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x00002000
_PROC_THREAD_ATTRIBUTE_HANDLE_LIST = 0x00020002
_PROC_THREAD_ATTRIBUTE_JOB_LIST = 0x0002000D
_STARTF_USESTDHANDLES = 0x00000100
_EXTENDED_STARTUPINFO_PRESENT = 0x00080000
_GENERIC_ALL = 0x10000000
_WAIT_OBJECT_0 = 0
_WAIT_TIMEOUT = 258


def _win_function(library, name, result, *arguments):
    function = getattr(library, name)
    function.restype = result
    function.argtypes = arguments
    return function


def _win_check(result):
    if not result:
        raise C.WinError(C.get_last_error())
    return result


class _WindowsProcess:
    def __init__(self, handle, wait, exit_code):
        self._handle = handle
        self._wait = wait
        self._exit_code = exit_code

    def poll(self) -> int | None:
        result = self._wait(self._handle, 0)
        if result == _WAIT_TIMEOUT:
            return None
        if result != _WAIT_OBJECT_0:
            raise C.WinError(C.get_last_error())
        code = W.DWORD()
        _win_check(self._exit_code(self._handle, C.byref(code)))
        return code.value


@contextmanager
def _launch_windows(
    command: list[str], log: BinaryIO, isolated_desktop: bool
) -> Iterator[HostProcess]:
    import msvcrt

    kernel = C.WinDLL("kernel32", use_last_error=True)
    pointer = C.c_void_p
    create_job = _win_function(kernel, "CreateJobObjectW", W.HANDLE, pointer, W.LPCWSTR)
    close = _win_function(kernel, "CloseHandle", W.BOOL, W.HANDLE)
    set_job = _win_function(
        kernel, "SetInformationJobObject", W.BOOL, W.HANDLE, C.c_int, pointer, W.DWORD
    )
    initialize_attributes = _win_function(
        kernel, "InitializeProcThreadAttributeList", W.BOOL,
        pointer, W.DWORD, W.DWORD, C.POINTER(C.c_size_t),
    )
    update_attribute = _win_function(
        kernel, "UpdateProcThreadAttribute", W.BOOL,
        pointer, W.DWORD, C.c_size_t, pointer, C.c_size_t, pointer, pointer,
    )
    delete_attributes = _win_function(
        kernel, "DeleteProcThreadAttributeList", None, pointer
    )
    create_process = _win_function(
        kernel, "CreateProcessW", W.BOOL,
        W.LPCWSTR, W.LPWSTR, pointer, pointer, W.BOOL, W.DWORD,
        pointer, W.LPCWSTR, C.POINTER(_StartupInfoEx),
        C.POINTER(_ProcessInformation),
    )
    wait = _win_function(kernel, "WaitForSingleObject", W.DWORD, W.HANDLE, W.DWORD)
    exit_code = _win_function(
        kernel, "GetExitCodeProcess", W.BOOL, W.HANDLE, C.POINTER(W.DWORD)
    )

    with ExitStack() as resources:
        desktop_name = None
        if isolated_desktop:
            user = C.WinDLL("user32", use_last_error=True)
            create_desktop = _win_function(
                user, "CreateDesktopW", W.HANDLE,
                W.LPCWSTR, W.LPCWSTR, pointer, W.DWORD, W.DWORD, pointer,
            )
            close_desktop = _win_function(user, "CloseDesktop", W.BOOL, W.HANDLE)
            current_thread = _win_function(kernel, "GetCurrentThreadId", W.DWORD)
            get_desktop = _win_function(user, "GetThreadDesktop", W.HANDLE, W.DWORD)
            set_desktop = _win_function(user, "SetThreadDesktop", W.BOOL, W.HANDLE)
            original = _win_check(get_desktop(current_thread()))
            desktop_name = f"WebRust2-MSE-{uuid4().hex}"
            desktop = _win_check(
                create_desktop(desktop_name, None, None, 0, _GENERIC_ALL, None)
            )
            resources.callback(close_desktop, desktop)
            # CreateDesktopW can attach this thread to the new desktop.
            _win_check(set_desktop(original))

        with ExitStack() as supervision:
            job = _win_check(create_job(None, None))
            supervision.callback(close, job)
            limits = _JobLimits()
            limits.basic.limit_flags = _JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            _win_check(set_job(
                job, _JOB_OBJECT_EXTENDED_LIMIT_INFORMATION, C.byref(limits),
                C.sizeof(limits),
            ))

            with ExitStack() as setup:
                null = setup.enter_context(open(os.devnull, "rb"))
                stdin_fd = os.dup(null.fileno())
                setup.callback(os.close, stdin_fd)
                log_fd = os.dup(log.fileno())
                setup.callback(os.close, log_fd)
                os.set_inheritable(stdin_fd, True)
                os.set_inheritable(log_fd, True)
                stdin = msvcrt.get_osfhandle(stdin_fd)
                output = msvcrt.get_osfhandle(log_fd)
                inherited_handles = (W.HANDLE * 2)(stdin, output)
                assigned_jobs = (W.HANDLE * 1)(job)

                size = C.c_size_t()
                initialize_attributes(None, 2, 0, C.byref(size))
                if not size.value:
                    raise C.WinError(C.get_last_error())
                attributes = C.create_string_buffer(size.value)
                _win_check(initialize_attributes(attributes, 2, 0, C.byref(size)))
                setup.callback(delete_attributes, attributes)
                for attribute, value in (
                    (_PROC_THREAD_ATTRIBUTE_HANDLE_LIST, inherited_handles),
                    (_PROC_THREAD_ATTRIBUTE_JOB_LIST, assigned_jobs),
                ):
                    _win_check(update_attribute(
                        attributes, 0, attribute, value, C.sizeof(value), None, None
                    ))

                # Assign the job at creation so the host cannot start outside it.
                startup = _StartupInfoEx()
                startup.startup.size = C.sizeof(startup)
                startup.startup.desktop = desktop_name
                startup.startup.flags = _STARTF_USESTDHANDLES
                startup.startup.stdin = stdin
                startup.startup.stdout = output
                startup.startup.stderr = output
                startup.attributes = C.cast(attributes, pointer)
                info = _ProcessInformation()
                command_line = C.create_unicode_buffer(subprocess.list2cmdline(command))
                _win_check(create_process(
                    command[0], command_line, None, None, True,
                    _EXTENDED_STARTUPINFO_PRESENT, None, None,
                    C.byref(startup), C.byref(info),
                ))
                resources.callback(close, info.process)
                setup.callback(close, info.thread)
                # Close the job before waiting, with the process handle still valid.
                pending = supervision.pop_all()
                supervision.callback(wait, info.process, 5000)
                supervision.callback(pending.close)
            yield _WindowsProcess(info.process, wait, exit_code)
