// SPDX-License-Identifier: MPL-2.0

use crate::memory_report::MemoryReport;
use std::cell::Cell;
use std::fs::File;
use std::io::{self, Write};
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::json;
use servo::{JSValue, LoadStatus, WebView};

const PERIOD: Duration = Duration::from_secs(1);
const LIMIT: Duration = Duration::from_secs(15);

// The page can replace JavaScript builtins. Never write raw script output,
// page text, URLs, or exception details to the diagnostic stream.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Sample {
    mse: bool,
    mse_mp4: bool,
    mse_webm: bool,
    video_count: u32,
    expected_document: bool,
    primary: bool,
    blocked: bool,
    issues: u32,
    video: Option<Video>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Video {
    width: u32,
    height: u32,
    current_time: Option<f64>,
    duration: Option<f64>,
    ready_state: u8,
    network_state: u8,
    paused: bool,
    ended: bool,
    muted: bool,
    error_code: Option<u8>,
    blob_source: bool,
    buffered_count: u32,
    buffered_start: Option<f64>,
    buffered_end: Option<f64>,
    unbounded: bool,
    seeking: bool,
    total_video_frames: Option<u32>,
    dropped_video_frames: Option<u32>,
}

type Reply = Result<Sample, &'static str>;

pub struct Probe {
    report: File,
    script: String,
    start: Instant,
    next: Instant,
    pending: Option<Rc<Cell<Option<Reply>>>>,
    request_memory: bool,
    memory: Option<MemoryReport>,
}

fn script(muted: bool, expected: &str, child: bool) -> String {
    include_str!("probe.js")
        .replace("__MUTE__", if muted { "true" } else { "false" })
        .replace("__CHILD__", if child { "true" } else { "false" })
        .replace("__EXPECTED__", &json!(expected).to_string())
}

pub fn frame_script(page: &webrust2_media::loopback::TwitchPage, muted: bool) -> String {
    let player = page.frame_url().as_str();
    include_str!("frame_probe.js")
        .replace("__WRAPPER__", &json!(page.url().as_str()).to_string())
        .replace("__PLAYER__", &json!(player).to_string())
        .replace("__READ_FRAME__", script(muted, player, true).trim())
}

impl Probe {
    pub fn new(
        mut report: File,
        muted: bool,
        expected: &str,
        request_memory: bool,
    ) -> io::Result<Self> {
        writeln!(report, "{}", json!({"event": "start", "muted": muted}))?;
        servo_media_gstreamer::mse_probe::enable();
        let start = Instant::now();
        Ok(Self {
            report,
            script: script(muted, expected, false),
            start,
            next: start + PERIOD,
            pending: None,
            request_memory,
            memory: None,
        })
    }

    /// Called after Servo has drained its callbacks. Only one asynchronous
    /// evaluation can be pending, even when a document stops responding.
    pub fn poll(&mut self, view: &WebView, servo: &servo::Servo) -> io::Result<Option<Instant>> {
        let now = Instant::now();
        let elapsed = (now - self.start).as_millis() as u64;
        // The opt-in reporter walks heaps and can perturb timings. Request once,
        // well into the run, without stalling the UI while workers respond.
        if self.request_memory && (7_000..9_800).contains(&elapsed) {
            self.request_memory = false;
            self.memory = Some(MemoryReport::request(servo, now));
        }
        if let Some(collection) = self.memory.as_mut()
            && let Some(mut event) = collection.poll(now)
        {
            event["elapsedMs"] = json!(elapsed);
            writeln!(self.report, "{event}")?;
            self.memory = None;
        }
        if let Some(reply) = self.pending.as_ref().and_then(|slot| slot.take()) {
            self.pending = None;
            match reply {
                Ok(sample) => {
                    let mut line = json!(sample);
                    line["event"] = json!("sample");
                    line["elapsedMs"] = json!(elapsed);
                    let [avc, vp9, av1, other, converted] =
                        servo_media_gstreamer::mse_probe::counts();
                    line["nativeBuffers"] = json!({
                        "d3d11Avc": avc, "d3d11Vp9": vp9, "d3d11Av1": av1,
                        "otherVideo": other, "d3d11Convert": converted
                    });
                    writeln!(self.report, "{line}")?;
                }
                Err(code) => self.error(elapsed, code)?,
            }
        }
        let deadline = self.start + LIMIT;
        if now >= deadline && (self.pending.is_none() || now >= deadline + PERIOD) {
            if self.pending.is_some() {
                self.error(elapsed, "evaluation_timeout")?;
            } else if view.load_status() == LoadStatus::Started {
                self.error(elapsed, "document_timeout")?;
            }
            writeln!(
                self.report,
                "{}",
                json!({"event": "end", "elapsedMs": elapsed})
            )?;
            return Ok(None);
        }
        if now >= deadline {
            return Ok(Some(deadline + PERIOD));
        }
        if now >= self.next && deadline - now > Duration::from_millis(300) {
            self.next = now + PERIOD;
            if self.pending.is_none() && view.load_status() != LoadStatus::Started {
                let slot = Rc::new(Cell::new(None));
                self.pending = Some(slot.clone());
                view.evaluate_javascript(&self.script, move |result| {
                    slot.set(Some(match result {
                        Ok(JSValue::String(s)) if s.len() <= 2048 => {
                            serde_json::from_str(&s).map_err(|_| "invalid_sample")
                        }
                        Ok(_) => Err("invalid_sample"),
                        Err(_) => Err("evaluation_failed"),
                    }));
                });
            }
        }
        Ok(Some(if self.next <= now {
            deadline
        } else {
            self.next.min(deadline)
        }))
    }

    fn error(&mut self, elapsed: u64, code: &'static str) -> io::Result<()> {
        writeln!(
            self.report,
            "{}",
            json!({"event": "error", "elapsedMs": elapsed, "code": code})
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_does_not_forward_arbitrary_page_fields() {
        let mut value = json!({
            "mse": true, "mseMp4": true, "mseWebm": false,
            "videoCount": 1, "primary": true, "expectedDocument": true, "blocked": false, "issues": 0,
            "video": {
                "width": 640, "height": 360, "currentTime": 1.25,
                "duration": null, "readyState": 4, "networkState": 1,
                "paused": false, "ended": false, "muted": true, "errorCode": null,
                "bufferedStart": 0.0, "bufferedEnd": 8.5, "unbounded": false, "seeking": false,
                "blobSource": true, "bufferedCount": 1, "totalVideoFrames": null, "droppedVideoFrames": null
            }
        });
        let sample = serde_json::from_value::<Sample>(value.clone()).unwrap();
        assert_eq!(json!(sample), value);
        value["video"]["src"] = json!("unexpected");
        assert!(serde_json::from_value::<Sample>(value).is_err());
    }
}
