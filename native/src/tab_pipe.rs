// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::os::windows::io::{FromRawHandle, OwnedHandle, RawHandle};
use std::thread;

use url::Url;
use winit::event_loop::EventLoopProxy;

use super::{Failure, Signal, destination, x_session};

const HANDLE_ENV: &str = "WEBRUST2_TAB_PIPE";
const FILE_TYPE_PIPE: u32 = 3;
const HANDLE_FLAG_INHERIT: u32 = 1;
const MAX_RECORD_BYTES: usize = 8192;
const MAX_SLOT: u64 = 256;
const MAX_ACTIVE: usize = 8;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetFileType(handle: RawHandle) -> u32;
    fn SetHandleInformation(handle: RawHandle, mask: u32, flags: u32) -> i32;
}

pub(super) fn start(proxy: EventLoopProxy<Signal>, initial: &Url) -> Result<bool, Failure> {
    let Some(raw) = std::env::var_os(HANDLE_ENV) else {
        return Ok(false);
    };
    if !x_session::allows_launch(initial) {
        return Err(
            "Tab pipe requires an initial HTTPS x.com destination without query or fragment".into(),
        );
    }
    let handle = raw
        .to_str()
        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&n| n != 0 && n != usize::MAX)
        .ok_or("Invalid WEBRUST2_TAB_PIPE handle")? as RawHandle;

    // SAFETY: GetFileType validates the numeric handle without taking ownership.
    if unsafe { GetFileType(handle) } != FILE_TYPE_PIPE {
        return Err("WEBRUST2_TAB_PIPE must refer to an inherited pipe".into());
    }
    // SAFETY: The launcher transfers the inherited read handle exclusively to this module.
    let owned = unsafe { OwnedHandle::from_raw_handle(handle) };
    // SAFETY: The handle is valid and remains owned while its inheritance flag is cleared.
    if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) } == 0 {
        return Err(io::Error::last_os_error().into());
    }

    thread::Builder::new()
        .name("webrust2-tab-pipe".into())
        .spawn(move || {
            let mut input = BufReader::new(File::from(owned));
            let mut buffer = Vec::new();
            let mut slots = Slots::new();
            while let Some(signal) =
                read_record(&mut input, &mut buffer).and_then(|record| slots.accept(record))
            {
                if proxy.send_event(signal).is_err() {
                    return;
                }
            }
            let _ = proxy.send_event(Signal::StopHost);
        })?;
    Ok(true)
}

fn read_record<'a>(input: &mut impl BufRead, buffer: &'a mut Vec<u8>) -> Option<&'a str> {
    buffer.clear();
    let len = input
        .take(MAX_RECORD_BYTES as u64)
        .read_until(b'\n', buffer)
        .ok()?;
    let record = buffer[..len].strip_suffix(b"\n")?;
    std::str::from_utf8(record).ok()
}

struct Slots {
    last: u64,
    active: BTreeSet<u64>,
}

impl Slots {
    fn new() -> Self {
        Self {
            last: 1,
            active: BTreeSet::from([1]),
        }
    }

    fn accept(&mut self, record: &str) -> Option<Signal> {
        let (command, rest) = record.split_once(' ')?;
        match command {
            "OPEN" => {
                let (slot, raw_url) = rest.split_once(' ')?;
                let slot = parse_slot(slot)?;
                if slot <= self.last || self.active.len() >= MAX_ACTIVE {
                    return None;
                }
                let url = destination::parse(raw_url).filter(x_session::allows_launch)?;
                self.last = slot;
                self.active.insert(slot);
                Some(Signal::OpenTab(slot, url))
            }
            "NAV" => {
                let (slot, raw_url) = rest.split_once(' ')?;
                let slot = parse_slot(slot)?;
                if !self.active.contains(&slot) {
                    return None;
                }
                let url = destination::parse(raw_url).filter(x_session::allows_launch)?;
                Some(Signal::NavigateTab(slot, url))
            }
            "CLOSE" => {
                let slot = parse_slot(rest)?;
                self.active.remove(&slot).then_some(Signal::CloseTab(slot))
            }
            _ => None,
        }
    }
}

fn parse_slot(raw: &str) -> Option<u64> {
    if !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse()
        .ok()
        .filter(|slot| (1..=MAX_SLOT).contains(slot))
}

pub(super) fn mark_loaded(window: &winit::window::Window) -> bool {
    set_property(window, c"WebRust2.XLoadComplete", 1)
}

pub(super) fn set_property(
    window: &winit::window::Window,
    key: &std::ffi::CStr,
    value: isize,
) -> bool {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetPropA(hwnd: isize, name: *const std::ffi::c_char, value: isize) -> i32;
    }
    let Ok(handle) = window.window_handle() else {
        return false;
    };
    let RawWindowHandle::Win32(raw) = handle.as_raw() else {
        return false;
    };
    // SAFETY: this UI thread owns the live window, the key is NUL terminated and the value is numeric.
    unsafe { SetPropA(raw.hwnd.get(), key.as_ptr(), value) != 0 }
}

use std::time::{Duration, Instant};

pub(super) struct Maintenance {
    start: Instant,
    trim: bool,
    compacted: bool,
    reclaimed: Option<Instant>,
    report: bool,
    pending: Option<super::memory_report::MemoryReport>,
}
impl Maintenance {
    pub(super) fn new() -> Self {
        Self {
            start: Instant::now(),
            compacted: false,
            reclaimed: None,
            trim: std::env::var("WEBRUST2_TAB_MEMORY").as_deref() != Ok("baseline"),
            report: std::env::var("WEBRUST2_TAB_REPORT").as_deref() == Ok("1"),
            pending: None,
        }
    }
    pub(super) fn tick(&mut self, servo: &servo::Servo, pages: &[super::Page]) -> Instant {
        let now = Instant::now();
        let age = now.duration_since(self.start);
        if self.trim && pages.len() > 1 && age >= Duration::from_secs(14) {
            self.trim = false;
            // Release free segments once after concurrent startup. Never page
            // live allocations out of the process to lower a working-set counter.
            let _ = thread::Builder::new().name("tab-heap".into()).spawn(|| {
                let _ = super::process_heap::optimize();
            });
        }
        if !self.compacted
            && age >= Duration::from_secs(20)
            && pages.len() > 1
            && pages.iter().all(|p| p.target.is_some() && p.reported_load)
        {
            self.compacted = true;
            let _ = thread::Builder::new().name("tab-idle".into()).spawn(|| {
                let _ = super::process_heap::optimize();
            });
        }
        // Compact only free heap segments after a burst of pooled tab
        // switches, once the painters have finished releasing stale resources.
        if self.compacted
            && pages.iter().filter_map(|p| p.activated.get()).count() >= 2
            && let Some(last) = pages.iter().filter_map(|p| p.activated.get()).max()
            && now.duration_since(last) >= Duration::from_secs(2)
            && self.reclaimed.is_none_or(|prev| {
                last > prev && now.duration_since(prev) >= Duration::from_secs(45)
            })
        {
            self.reclaimed = Some(now);
            let _ = thread::Builder::new().name("tab-reclaim".into()).spawn(|| {
                let _ = super::process_heap::optimize();
            });
        }
        if self.report && age >= Duration::from_secs(16) {
            self.report = false;
            self.pending = Some(super::memory_report::MemoryReport::request(servo, now));
        }
        if let Some(event) = self.pending.as_mut().and_then(|p| p.poll(now)) {
            self.pending = None;
            if let Some(page) = pages.first() {
                let window = &page.delegate.window;
                for (key, metric) in [
                    (c"WebRust2.JsMalloc", "jsMallocHeap"),
                    (c"WebRust2.JsNonHeap", "jsNonHeap"),
                    (c"WebRust2.JsUsed", "jsGcHeapUsed"),
                    (c"WebRust2.JsUnused", "jsGcHeapUnused"),
                    (c"WebRust2.JsAdmin", "jsGcHeapAdmin"),
                    (c"WebRust2.HttpCache", "httpCache"),
                    (c"WebRust2.Images", "imageCache"),
                    (c"WebRust2.RenderImages", "webRenderImages"),
                    (c"WebRust2.Dom", "domTreeNodes"),
                    (c"WebRust2.Layout", "layoutTrees"),
                ] {
                    if let Some(bytes) = event["bytes"][metric].as_u64() {
                        set_property(window, key, bytes as isize);
                    }
                }
                for (key, metric) in [
                    (c"WebRust2.HeapLive", "allocated"),
                    (c"WebRust2.HeapCommit", "committed"),
                ] {
                    if let Some(bytes) = event["processHeap"][metric].as_u64() {
                        set_property(window, key, bytes as isize);
                    }
                }
                if let Some(count) = event["jsRuntimesReported"].as_u64() {
                    set_property(window, c"WebRust2.Runtimes", count as isize);
                }
            }
        }
        now + Duration::from_millis(100)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_and_closes_monotonically_numbered_slots() {
        let mut slots = Slots::new();
        assert!(matches!(slots.accept("CLOSE 1"), Some(Signal::CloseTab(1))));
        assert!(slots.accept("CLOSE 1").is_none());
        assert!(slots.accept("OPEN 1 https://x.com/").is_none());
        assert!(matches!(
            slots.accept("OPEN 2 https://x.com/home"),
            Some(Signal::OpenTab(2, url)) if url.as_str() == "https://x.com/home"
        ));
        assert!(matches!(slots.accept("CLOSE 2"), Some(Signal::CloseTab(2))));
        assert!(slots.accept("OPEN 2 https://x.com/").is_none());
        assert!(slots.accept("OPEN 257 https://x.com/").is_none());
        assert!(matches!(
            slots.accept("OPEN 256 https://x.com:443/"),
            Some(Signal::OpenTab(256, _))
        ));
        assert!(slots.accept("OPEN 255 https://x.com/").is_none());
    }

    #[test]
    fn limits_active_slots_including_the_initial_tab() {
        let mut slots = Slots::new();
        for slot in 2..=MAX_ACTIVE {
            assert!(
                slots
                    .accept(&format!("OPEN {slot} https://x.com/"))
                    .is_some()
            );
        }
        assert!(slots.accept("OPEN 9 https://x.com/").is_none());
        assert!(slots.accept("CLOSE 1").is_some());
        assert!(slots.accept("OPEN 9 https://x.com/").is_some());
    }

    #[test]
    fn navigates_only_live_slots_to_safe_x_destinations() {
        let mut slots = Slots::new();
        assert!(matches!(
            slots.accept("NAV 1 https://x.com/i/flow/login"),
            Some(Signal::NavigateTab(1, url)) if url.path() == "/i/flow/login"
        ));
        assert!(slots.accept("NAV 2 https://x.com/home").is_none());
        assert!(slots.accept("NAV 1 https://example.org/").is_none());
        assert!(slots.accept("NAV 1 https://x.com/home?private=1").is_none());
        assert!(slots.accept("NAV 1 https://x.com/home#private").is_none());
        assert!(slots.accept("CLOSE 1").is_some());
        assert!(slots.accept("NAV 1 https://x.com/home").is_none());
        assert!(slots.accept("OPEN 2 https://x.com/home").is_some());
    }

    #[test]
    fn rejects_non_x_origins_credentials_and_malformed_commands() {
        let mut slots = Slots::new();
        for record in [
            "OPEN 2 https://x.com.example/",
            "OPEN 2 https://www.x.com/",
            "OPEN 2 https://x.com:444/",
            "OPEN 2 http://x.com/",
            "OPEN 2 https://user:secret@x.com/",
            "OPEN 2 https://@x.com/",
            "OPEN 2 https://x.com\\@example.org/",
            "OPEN 2 https://x.com/ extra",
            "OPEN 2 https://x.com/\r",
            "OPEN +2 https://x.com/",
            "OPEN  2 https://x.com/",
            "CLOSE 1 extra",
            "OPENED 2 https://x.com/",
        ] {
            assert!(slots.accept(record).is_none(), "{record:?}");
        }
        assert!(slots.accept("OPEN 2 https://x.com/@user").is_some());
    }

    #[test]
    fn requires_utf8_lf_terminated_records_within_the_limit() {
        let mut buffer = Vec::new();
        let mut input = &b"CLOSE 1\nOPEN 2 https://x.com/\n"[..];
        assert_eq!(read_record(&mut input, &mut buffer), Some("CLOSE 1"));
        assert_eq!(
            read_record(&mut input, &mut buffer),
            Some("OPEN 2 https://x.com/")
        );
        assert!(read_record(&mut input, &mut buffer).is_none());
        assert!(read_record(&mut &b"CLOSE 1"[..], &mut buffer).is_none());
        assert!(read_record(&mut &b"\xff\n"[..], &mut buffer).is_none());

        let mut overlong = vec![b'x'; MAX_RECORD_BYTES];
        overlong.push(b'\n');
        assert!(read_record(&mut overlong.as_slice(), &mut buffer).is_none());
        assert_eq!(buffer.len(), MAX_RECORD_BYTES);
        overlong[MAX_RECORD_BYTES - 1] = b'\n';
        assert_eq!(
            read_record(&mut overlong.as_slice(), &mut buffer)
                .unwrap()
                .len(),
            MAX_RECORD_BYTES - 1
        );
    }
}

// Noninteractive stations report IsWindowVisible=false even for a selected
// child. Read only the host container style, never focus or inject input.
pub(super) fn selected(window: &winit::window::Window) -> bool {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetParent(hwnd: isize) -> isize;
        fn GetWindowLongW(hwnd: isize, index: i32) -> i32;
    }
    let Ok(handle) = window.window_handle() else {
        return false;
    };
    let RawWindowHandle::Win32(raw) = handle.as_raw() else {
        return false;
    };
    // SAFETY: read-only Win32 queries on a live child window, no pointers.
    unsafe {
        let parent = GetParent(raw.hwnd.get());
        parent != 0 && GetWindowLongW(parent, -16) & 0x10000000 != 0
    }
}

pub(super) fn verify_state(page: &super::Page, write: bool) {
    let n = page.delegate.slot;
    let window = page.delegate.window.clone();
    let rgb = color(n);
    let script = if write {
        format!(
            r#"(()=>{{
          if (Object.hasOwn(window,'__astraTestSlot') || document.getElementById('astra-test-slot')) return 'collision';
          window.__astraTestSlot = {n};
          const box = document.createElement('dialog');
          box.id='astra-test-slot';
          box.dataset.slot='{n}';
          box.style.cssText='position:fixed!important;left:0!important;top:0!important;margin:0!important;padding:0!important;border:none!important;width:100vw!important;height:100vh!important;max-width:none!important;max-height:none!important;display:block!important;z-index:2147483647!important;background:rgb({},{},{})!important';
          document.documentElement.appendChild(box);
          if (box.showModal) {{ try {{ box.showModal(); }} catch (_) {{ box.open=true; }} }} else box.setAttribute('open','');
          return 'pass';
        }})()"#,
            rgb[0], rgb[1], rgb[2]
        )
    } else {
        format!(
            "window.__astraTestSlot === {n} && document.getElementById('astra-test-slot')?.dataset.slot === '{n}' ? 'pass' : 'fail'"
        )
    };
    page.view.evaluate_javascript(script, move |result| {
        if matches!(result,Ok(servo::JSValue::String(s)) if s == "pass") {
            set_property(
                &window,
                if write {
                    c"WebRust2.TestWrite"
                } else {
                    c"WebRust2.TestRead"
                },
                1,
            );
        }
    });
}

fn color(slot: u64) -> [u8; 3] {
    let n = slot as u8;
    [
        if n & 1 == 0 { 32 } else { 216 },
        if n & 2 == 0 { 48 } else { 208 },
        if n & 4 == 0 { 64 } else { 192 },
    ]
}

// Diagnostic profile only. Check the synthetic marker just before presentation.
// Never store framebuffer contents or send any site data to the parent.
pub(super) fn content_check(page: &super::Page) {
    let window = page.delegate.window.clone();
    // Report presence only in the disposable trial. Never read the field value.
    page.view.evaluate_javascript(
        r#"[
            document.getElementsByTagName('*').length >= 100 && document.querySelector('main,[role=main],button,[role=button]'),
            document.querySelector('input[autocomplete="username"], input[name="text"]'),
            document[Symbol.for('webrust2.xAutoplay')],
            typeof MediaSource === 'function'
        ].map(value => value ? '1' : '0').join('')"#,
        move |result| {
            if let Ok(servo::JSValue::String(flags)) = result {
                for (flag, key) in flags.bytes().zip([
                    c"WebRust2.ContentReady",
                    c"WebRust2.LoginField",
                    c"WebRust2.SmartAutoplay",
                    c"WebRust2.MediaSource",
                ]) {
                    if flag == b'1' {
                        set_property(&window, key, 1);
                    }
                }
            }
        },
    );
}

pub(super) fn verify_pixel(page: &super::Page, source: bool) -> bool {
    use servo::RenderingContext;
    let size = page.context.size();
    let x = (size.width / 2) as i32;
    let y = (size.height / 2) as i32;
    let area = euclid::Box2D::new(euclid::point2(x, y), euclid::point2(x + 1, y + 1));
    let data = if source {
        page.view.rendering_context().read_to_image(area)
    } else {
        page.context.read_to_image(area)
    };
    let Some(pixel) = data else {
        return false;
    };
    let expected = color(page.delegate.slot);
    pixel
        .get_pixel(0, 0)
        .0
        .iter()
        .zip(expected)
        .all(|(a, b)| a.abs_diff(b) <= 4)
        && set_property(
            &page.delegate.window,
            if source {
                c"WebRust2.TestSource"
            } else {
                c"WebRust2.TestPixel"
            },
            1,
        )
}
