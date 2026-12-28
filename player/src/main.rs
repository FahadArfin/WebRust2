#![windows_subsystem = "windows"]

mod browser;
mod probe;

use browser::Options;
use std::{cell::RefCell, env, io::Write, process::ExitCode, thread, time::Duration};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::{
    core::{w, Error, Result},
    Win32::{
        Foundation::*,
        System::{Com::*, LibraryLoader::*},
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
};

impl Options {
    fn parse() -> Option<Self> {
        let (mut muted, mut probe, mut standard) = (false, false, false);
        let mut player = None;
        let mut args = env::args_os().skip(1);
        let mut report = None;
        while let Some(arg) = args.next() {
            match arg.to_str()? {
                "--muted" if !muted => muted = true,
                "--probe" if !probe => probe = true,
                "--report" if report.is_none() => {
                    let path = std::path::PathBuf::from(args.next()?);
                    if !path.is_absolute() || path.extension()?.to_str()? != "jsonl" {
                        return None;
                    }
                    report = Some(path);
                }
                "--standard-js" if !standard => standard = true,
                raw if player.is_none() => player = Some(webrust2_media::Player::parse(raw)?),
                _ => return None,
            }
        }
        if report.is_some() && !probe {
            return None;
        }
        Some(Self {
            player: player?,
            muted,
            probe,
            standard,
            report,
        })
    }
}

fn main() -> ExitCode {
    let Some(options) = Options::parse() else {
        let _ = writeln!(std::io::stderr(), "Usage: webrust2-player [--standard-js] [--muted] [--probe [--report ABSOLUTE_NEW_FILE.jsonl]] HTTPS_MEDIA_URL");
        return ExitCode::from(2);
    };
    if run(options).is_err() {
        let _ = writeln!(
            std::io::stderr(),
            "Cannot start private player. Check stable WebView2 and remove WebView2 overrides."
        );
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn run(options: Options) -> Result<()> {
    if env::vars_os().any(|(k, v)| {
        !v.is_empty()
            && k.to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("WEBVIEW2_")
    }) {
        return Err(E_ACCESSDENIED.into());
    }
    let folder = tempfile::Builder::new()
        .prefix("webrust2-player-")
        .tempdir()
        .map_err(|_| E_FAIL)?;
    // All COM objects live on the UI apartment and drop before it is torn down.
    let result = unsafe {
        SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS)?;
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let result = window(options, folder.path());
        CoUninitialize();
        result
    };
    // The broker can hold profile files briefly after Controller.Close.
    for _ in 0..30 {
        if std::fs::remove_dir_all(folder.path()).is_ok() {
            return result;
        }
        thread::sleep(Duration::from_millis(100));
    }
    folder.close().map_err(|_| E_FAIL)?;
    result
}

thread_local! {
    static VIEW: RefCell<Option<ICoreWebView2Controller>> = const { RefCell::new(None) };
}

fn window(options: Options, path: &std::path::Path) -> Result<()> {
    unsafe {
        let class = WNDCLASSW {
            lpszClassName: w!("WebRust2Player"),
            hInstance: GetModuleHandleW(None)?.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpfnWndProc: Some(window_proc),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(Error::from_win32());
        }
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class.lpszClassName,
            w!("WebRust2 Player"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1024,
            616,
            None,
            None,
            Some(class.hInstance),
            None,
        )?;
        let result = show(hwnd, path, options);
        if let Some(controller) = VIEW.with(RefCell::take) {
            let _ = controller.Close();
        }
        let _ = DestroyWindow(hwnd);
        result
    }
}

fn show(hwnd: HWND, path: &std::path::Path, options: Options) -> Result<()> {
    let controller = browser::create(hwnd, path, options.standard)?;
    VIEW.with(|slot| slot.replace(Some(controller.clone())));
    let monitor = browser::configure(&controller, options)?;
    resize(hwnd, &controller)?;
    unsafe {
        if monitor.is_some() && SetTimer(Some(hwnd), 1, 1000, None) == 0 {
            return Err(E_FAIL.into());
        }
        let _ = ShowWindow(hwnd, SW_SHOW);
        let mut message = MSG::default();
        loop {
            match GetMessageW(&mut message, None, 0, 0).0 {
                -1 => return Err(Error::from_win32()),
                0 => return Ok(()),
                _ => {}
            }
            if message.hwnd == hwnd && message.message == WM_TIMER && message.wParam.0 == 1 {
                if let Some(probe) = &monitor {
                    probe.sample();
                }
                continue;
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn resize(hwnd: HWND, controller: &ICoreWebView2Controller) -> Result<()> {
    let mut rect = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut rect)?;
        if rect.right > 0 && rect.bottom > 0 {
            controller.SetBounds(rect)?;
        }
        controller.SetIsVisible(!IsIconic(hwnd).as_bool())
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // Clone outside RefCell borrows since calls into WebView2 can reenter.
    match msg {
        WM_CLOSE | WM_DESTROY => {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        WM_SIZE | WM_MOVE | WM_SETFOCUS => {
            if let Some(view) = VIEW.with(|v| v.borrow().clone()) {
                let _ = match msg {
                    WM_SIZE => resize(hwnd, &view),
                    WM_MOVE => view.NotifyParentWindowPositionChanged(),
                    _ => view.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC),
                };
            }
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, w, l)
}
