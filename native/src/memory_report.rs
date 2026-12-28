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
            }
            Err(status) => event["status"] = json!(status),
        }
        Some(event)
    }
}

#[derive(Default)]
struct Totals {
    bytes: BTreeMap<&'static str, u64>,
    js_runtimes: u32,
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
        for (index, entry) in reports.enumerate() {
            if index == MAX_REPORTS {
                totals.truncated = true;
                break;
            }
            if let Some(category) = category(&entry.path) {
                if category == "jsGcHeapUsed" {
                    totals.js_runtimes += 1;
                }
                let total = totals.bytes.entry(category).or_default();
                *total = total.saturating_add(entry.size as u64);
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
