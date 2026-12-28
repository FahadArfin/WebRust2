// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use servo::Servo;
use servo::profile_traits::mem::MemoryReportResult;
use servo_base::generic_channel::GenericCallback;

const LIMIT: Duration = Duration::from_secs(5);
const MAX_REPORTS: usize = 8_192;
// Preserve the bounded JSONL record size even on worker-heavy pages.
const MAX_JS_RUNTIME_ROWS: usize = 64;

type Reply = (Instant, Result<Totals, ()>);

enum State {
    Pending(Receiver<Reply>),
    Unavailable,
    Done,
}

pub struct MemoryReport {
    started: Instant,
    state: State,
}

impl MemoryReport {
    pub fn request(servo: &Servo, now: Instant) -> Self {
        let mut report = Self {
            started: now,
            state: State::Unavailable,
        };
        // Servo's profiler also writes an allocation dump if this variable is set.
        if std::env::var_os("UNTRACKED_LOG_FILE").is_some() {
            return report;
        }

        let (sender, receiver) = mpsc::sync_channel(1);
        let callback = GenericCallback::new(move |result: Result<MemoryReportResult, _>| {
            let totals = result.map(Totals::from_report).map_err(|_| ());
            let _ = sender.try_send((Instant::now(), totals));
        });
        if let Ok(callback) = callback {
            servo.create_memory_report(callback);
            report.state = State::Pending(receiver);
        }
        report
    }

    pub fn deadline(&self) -> Instant {
        self.started + LIMIT
    }

    pub fn poll(&mut self, now: Instant) -> Option<Value> {
        let (completed, outcome) = match &self.state {
            State::Pending(receiver) => match receiver.try_recv() {
                Ok((completed, result)) if completed <= self.deadline() => {
                    (completed, result.map_err(|_| "unavailable"))
                }
                Err(TryRecvError::Empty) if now < self.deadline() => return None,
                Err(TryRecvError::Disconnected) => (now, Err("unavailable")),
                _ => (self.deadline(), Err("timeout")),
            },
            State::Unavailable => (now, Err("unavailable")),
            State::Done => return None,
        };
        self.state = State::Done;

        let mut event = json!({
            "event": "memory",
            "source": "servo",
            "unit": "bytes",
            "collectionMs": completed.saturating_duration_since(self.started).as_millis() as u64,
        });
        match outcome {
            Ok(totals) => {
                let status = if totals.truncated {
                    "partial"
                } else if totals.bytes.is_empty() {
                    "unavailable"
                } else {
                    "ok"
                };
                event["status"] = json!(status);
                event["bytes"] = json!(totals.bytes);
                event["jsRuntimesReported"] = json!(totals.js_runtimes);
                if !totals.js_runtime_breakdown.is_empty() {
                    event["jsRuntimeBreakdown"] = json!(totals.js_runtime_breakdown);
                }
            }
            Err(status) => event["status"] = json!(status),
        }
        #[cfg(windows)]
        if let Some(heap) = process_heap() {
            // This overlaps Servo's categories. Neither committed bytes nor
            // the allocator's live bytes are a working set measurement.
            event["processHeap"] = heap;
        }
        Some(event)
    }
}

// The default process heap services the Windows Rust system allocator. Query
// only this stable handle; enumerating transient plugin heaps races teardown.
// HeapSummary is optional on older Windows versions.
#[cfg(windows)]
fn process_heap() -> Option<Value> {
    use std::ffi::{c_char, c_void};
    #[repr(C)]
    #[derive(Default)]
    struct Summary {
        cb: u32,
        allocated: usize,
        committed: usize,
        reserved: usize,
        max_reserve: usize,
    }
    type HeapSummary = unsafe extern "system" fn(*mut c_void, u32, *mut Summary) -> i32;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetProcessHeap() -> *mut c_void;
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    }

    let dll: Vec<u16> = "kernel32.dll".encode_utf16().chain([0]).collect();
    let mut heap = Summary {
        cb: size_of::<Summary>() as u32,
        ..Summary::default()
    };
    // SAFETY: Kernel32 is always loaded for this executable. The DLL and export
    // names are terminated, the signature is HEAP_SUMMARY from heapapi.h, and
    // the current process owns the returned heap throughout this function.
    unsafe {
        let module = GetModuleHandleW(dll.as_ptr());
        let handle = GetProcessHeap();
        if module.is_null() || handle.is_null() {
            return None;
        }
        let address = GetProcAddress(module, c"HeapSummary".as_ptr());
        if address.is_null() {
            return None;
        }
        let summary: HeapSummary = std::mem::transmute(address);
        if summary(handle, 0, &mut heap) == 0 {
            return None;
        }
    }
    Some(json!({
        "allocated": heap.allocated, "committed": heap.committed, "reserved": heap.reserved,
    }))
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct RuntimeBreakdown {
    kind: &'static str,
    nursery_capacity_bytes: u64,
    major_gc_count: u32,
    minor_gc_count: u32,
    startup_gc_count: u32,
    startup_gc_micros: u64,
    bytes: BTreeMap<&'static str, u64>,
}

impl RuntimeBreakdown {
    fn from_header(path: &[String], nursery_capacity_bytes: u64) -> Option<Self> {
        let [
            _,
            section,
            item,
            kind,
            major_gc_count,
            minor_gc_count,
            rest @ ..,
        ] = path
        else {
            return None;
        };
        let (startup_gc_count, startup_gc_micros) = match rest {
            [] => (0, 0),
            [count, micros] => (count.parse().ok()?, micros.parse().ok()?),
            _ => return None,
        };
        if section != "js" || item != "runtime" {
            return None;
        }
        let kind = match kind.as_str() {
            "window" => "window",
            "dedicated-worker" => "dedicated-worker",
            "shared-worker" => "shared-worker",
            "other-worker" => "other-worker",
            _ => return None,
        };
        Some(Self {
            kind,
            nursery_capacity_bytes,
            major_gc_count: major_gc_count.parse().ok()?,
            minor_gc_count: minor_gc_count.parse().ok()?,
            startup_gc_count,
            startup_gc_micros,
            bytes: BTreeMap::new(),
        })
    }
}

#[derive(Default)]
struct Totals {
    bytes: BTreeMap<&'static str, u64>,
    js_runtimes: u32,
    js_runtime_breakdown: Vec<RuntimeBreakdown>,
    truncated: bool,
}

impl Totals {
    fn from_report(report: MemoryReportResult) -> Self {
        let mut totals = Self::default();
        let reports = report
            .results
            .iter()
            .filter(|process| process.is_main_process)
            .flat_map(|process| &process.reports);
        // Servo appends each reporter's entries as a block. The runtime header
        // is followed by its existing JS byte reports, ending with non-heap.
        let mut pending_runtime: Option<RuntimeBreakdown> = None;
        for (index, entry) in reports.enumerate() {
            if index == MAX_REPORTS {
                totals.truncated = true;
                break;
            }
            let size = entry.size as u64;
            if let Some(runtime) = RuntimeBreakdown::from_header(&entry.path, size) {
                pending_runtime = Some(runtime);
                continue;
            }

            let category = category(&entry.path);
            if let Some(runtime) = &mut pending_runtime {
                if let Some(category) = category.filter(|category| category.starts_with("js")) {
                    runtime.bytes.insert(category, size);
                } else {
                    pending_runtime = None;
                }
            }
            if let Some(category) = category {
                if category == "jsGcHeapUsed" {
                    totals.js_runtimes += 1;
                }
                if category == "jsNonHeap"
                    && let Some(runtime) = pending_runtime.take()
                    && runtime.bytes.len() == 6
                {
                    if totals.js_runtime_breakdown.len() < MAX_JS_RUNTIME_ROWS {
                        totals.js_runtime_breakdown.push(runtime);
                    } else {
                        totals.truncated = true;
                    }
                }
                let total = totals.bytes.entry(category).or_default();
                *total = total.saturating_add(size);
            }
        }
        totals
    }
}

// The path may contain page URLs and names. Only these fixed labels leave the callback.
fn category(path: &[String]) -> Option<&'static str> {
    match path {
        [section] if section == "system-fonts" => Some("systemFonts"),
        [section, item] => match (section.as_str(), item.as_str()) {
            ("memory-cache", "public" | "private") => Some("httpCache"),
            ("webrender", "fonts") => Some("webRenderFonts"),
            ("webrender", "images") => Some("webRenderImages"),
            ("webrender", "display-list") => Some("webRenderDisplayList"),
            ("paint", "scroll-tree") => Some("paintScrollTree"),
            _ => None,
        },
        [section, _, item] if section == "canvas" && item == "backing-buffer" => {
            Some("canvasBackingBuffer")
        }
        [_, section, item] => match (section.as_str(), item.as_str()) {
            ("js", "malloc-heap") => Some("jsMallocHeap"),
            ("js", "non-heap") => Some("jsNonHeap"),
            ("layout-thread", "stylist") => Some("layoutStylist"),
            ("layout-thread", "box-tree" | "fragment-tree" | "stacking-context-tree") => {
                Some("layoutTrees")
            }
            ("layout-thread", "font-context") => Some("layoutFontContext"),
            (
                "image-cache",
                "cache" | "svg_id_map" | "broken_image_icon" | "svg_font_resolver" | "usvg_options",
            ) => Some("imageCache"),
            _ => None,
        },
        [_, section, group, item] => match (section.as_str(), group.as_str(), item.as_str()) {
            ("js", "gc-heap", "used") => Some("jsGcHeapUsed"),
            ("js", "gc-heap", "unused") => Some("jsGcHeapUnused"),
            ("js", "gc-heap", "admin") => Some("jsGcHeapAdmin"),
            ("js", "gc-heap", "decommitted") => Some("jsGcHeapDecommitted"),
            ("js", "dom", "element-nodes" | "text-nodes" | "attribute-nodes" | "other-nodes") => {
                Some("domTreeNodes")
            }
            _ => None,
        },
        [_, section, group, item, _, _]
            if section == "js" && group == "dom" && item == "out-of-tree" =>
        {
            Some("domOutOfTree")
        }
        _ => None,
    }
}
