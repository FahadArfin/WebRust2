//! Optional playback telemetry. Only emit numeric counters and a boolean.
use std::{
    cell::{Cell, RefCell},
    fs::File,
    io::Write,
    path::PathBuf,
    rc::Rc,
};
use webrust2_media::{Player, ROOT};
use webview2_com::{
    take_pwstr, ExecuteScriptCompletedHandler, FrameCreatedEventHandler,
    Microsoft::Web::WebView2::Win32::*,
};
use windows::{
    core::{Interface, Result, HSTRING, PWSTR},
    Win32::Foundation::{E_FAIL, E_POINTER},
};

pub struct Probe {
    core: ICoreWebView2_18,
    address: String,
    script: HSTRING,
    state: Rc<State>,
}
struct State {
    frame: RefCell<Option<ICoreWebView2Frame2>>,
    output: RefCell<Box<dyn Write>>,
    previous: Cell<Option<(f64, u64)>>,
    pending: Cell<bool>,
}

impl Probe {
    pub fn new(core: &ICoreWebView2_18, player: &Player, report: Option<PathBuf>) -> Result<Self> {
        let output: Box<dyn Write> = match report {
            Some(path) => Box::new(File::create_new(path).map_err(|_| E_FAIL)?),
            None => Box::new(std::io::stdout()),
        };
        let state = Rc::new(State {
            frame: RefCell::default(),
            output: RefCell::new(output),
            previous: Cell::new(None),
            pending: Cell::new(false),
        });
        let weak = Rc::downgrade(&state);
        let handler = FrameCreatedEventHandler::create(Box::new(move |_, args| {
            if let Some(owner) = weak.upgrade() {
                let frame =
                    unsafe { args.ok_or(E_POINTER)?.Frame()? }.cast::<ICoreWebView2Frame2>()?;
                owner.previous.set(None);
                owner.frame.replace(Some(frame));
            }
            Ok(())
        }));
        let mut token = 0;
        unsafe {
            core.add_FrameCreated(&handler, &mut token)?;
        }
        let embed = serde_json::Value::from(player.embed());
        let origin = serde_json::Value::from(ROOT.trim_end_matches('/'));
        let script = HSTRING::from(format!(
            r#"(() => {{
            if (parent !== top || self === top || window.name !== 'astra-player' ||
                location.ancestorOrigins[0] !== {origin} || location.href !== {embed}) return null;
            const v = document.querySelector('video');
            if (!v) return null;
            const q = v.getVideoPlaybackQuality();
            return [!v.paused && !v.ended && !v.seeking && v.readyState >= 2,
                v.videoWidth, v.videoHeight, v.currentTime, q.totalVideoFrames, q.droppedVideoFrames];
        }})()"#
        ));
        Ok(Self {
            core: core.clone(),
            address: player.address(),
            script,
            state,
        })
    }

    pub fn sample(&self) {
        if self.state.pending.get() {
            return;
        }
        let Some(frame) = self.state.frame.borrow().clone() else {
            return;
        };
        let mut raw = PWSTR::null();
        let read = unsafe { self.core.Source(&mut raw) };
        if take_pwstr(raw) != self.address || read.is_err() {
            return;
        }
        let weak = Rc::downgrade(&self.state);
        let done = ExecuteScriptCompletedHandler::create(Box::new(move |status, result| {
            if let Some(owner) = weak.upgrade() {
                owner.pending.set(false);
                if status.is_ok() {
                    owner.record(&result);
                }
            }
            Ok(())
        }));
        self.state.pending.set(true);
        if unsafe { frame.ExecuteScript(&self.script, &done) }.is_err() {
            self.state.pending.set(false);
        }
    }
}

impl State {
    fn record(&self, raw: &str) {
        type Sample = (bool, u32, u32, f64, u64, u64);
        let Ok((active, width, height, time, total, dropped)) = serde_json::from_str::<Sample>(raw)
        else {
            self.previous.set(None);
            return;
        };
        let presented = total.saturating_sub(dropped);
        let prior = self.previous.replace(Some((time, presented)));
        let playing = active
            && width > 0
            && height > 0
            && prior.is_some_and(|(t, n)| time > t && presented > n);
        let mut output = self.output.borrow_mut();
        let _ = writeln!(
            output,
            r#"{{"playing":{playing},"width":{width},"height":{height},"currentTime":{time},"totalVideoFrames":{total},"droppedVideoFrames":{dropped}}}"#
        );
        let _ = output.flush();
    }
}
