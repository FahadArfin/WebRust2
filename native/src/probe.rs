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
    #[serde(skip_serializing_if = "Option::is_none")]
    blocked_reason: Option<BlockReason>,
    issues: u32,
    video: Option<Video>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum BlockReason {
    Ad,
    Consent,
    Error,
    Gate,
    Dialog,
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

fn parse_sample(raw: &str) -> Reply {
    let sample: Sample = serde_json::from_str(raw).map_err(|_| "invalid_sample")?;
    if !sample.blocked && sample.blocked_reason.is_some() {
        return Err("invalid_sample");
    }
    Ok(sample)
}

pub struct Probe {
    report: File,
    script: String,
    start: Instant,
    next: Instant,
    limit: Duration,
    pending: Option<Rc<Cell<Option<Reply>>>>,
    request_memory: bool,
    memory: Option<MemoryReport>,
    fixture: Option<(url::Url, Instant)>,
    host_paints: u64,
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
        direct: bool,
        compact_gc: Option<crate::mse_args::CompactGc>,
    ) -> io::Result<Self> {
        let video_repaint = cfg!(windows)
            && std::env::var_os("WEBRUST2_D3D11_VIDEO_REPAINT").as_deref()
                == Some(std::ffi::OsStr::new("1"));
        let video_timing = cfg!(windows)
            && std::env::var_os("WEBRUST2_D3D11_VIDEO_TIMING").as_deref()
                == Some(std::ffi::OsStr::new("1"));
        writeln!(
            report,
            "{}",
            json!({
                "event": "start",
                "muted": muted,
                "compactJs": crate::compact_playback(!direct),
                "compactGc": compact_gc.map(|selector| match selector {
                    crate::mse_args::CompactGc::Malloc => "malloc",
                    crate::mse_args::CompactGc::Growth => "growth",
                    crate::mse_args::CompactGc::Nursery => "nursery",
                }),
                "angleBuild": cfg!(feature = "angle"),
                "streamUncached": crate::stream_uncached(!direct),
                "compactCache": crate::compact_cache(!direct),
                "compactMediaCache": crate::compact_media_cache(!direct),
                "discardHistoryDocuments": crate::discard_history_documents(),
                "startupGc": crate::startup_gc(!direct),
                "videoRepaint": video_repaint,
                "videoPaintCadence": video_repaint
                    && std::env::var_os("WEBRUST2_D3D11_VIDEO_PAINT_CADENCE").as_deref()
                        == Some(std::ffi::OsStr::new("1")),
                "videoTiming": video_timing,
            })
        )?;
        servo_media_gstreamer::mse_probe::enable();
        let fixture = (muted
            && direct
            && std::env::var_os("WEBRUST2_FIXTURE_PIXELS").as_deref()
                == Some(std::ffi::OsStr::new("1")))
        .then(|| url::Url::parse(expected).ok())
        .flatten()
        .filter(|url| {
            url.scheme() == "http"
                && url.host_str() == Some("127.0.0.1")
                && url.port().is_some()
                && url.query().is_none()
                && url.fragment().is_none()
        });
        #[cfg(all(windows, feature = "angle"))]
        if fixture.as_ref().is_some_and(|url| {
            url.username().is_empty()
                && url.password().is_none()
                && url
                    .path()
                    .strip_prefix('/')
                    .and_then(|path| path.split_once('/'))
                    .is_some_and(|(token, page)| {
                        page == "index.html"
                            && token.len() == 32
                            && token.bytes().all(|byte| {
                                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
                            })
                    })
        }) && std::env::var_os("WEBRUST2_FIXTURE_UPLOAD").as_deref()
            == Some(std::ffi::OsStr::new("1"))
        {
            servo_media_gstreamer::mse_probe::enable_fixture_upload();
        }
        let start = Instant::now();
        Ok(Self {
            report,
            script: script(muted, expected, false),
            start,
            next: start + PERIOD,
            // The live player can switch from its initial low-quality
            // rendition over ten seconds into the session.
            limit: if !direct && expected.starts_with("http://127.0.0.1:") {
                Duration::from_secs(21)
            } else {
                LIMIT
            },
            pending: None,
            request_memory,
            memory: None,
            fixture: fixture.map(|url| (url, start)),
            host_paints: 0,
        })
    }

    // Count every completed host paint, including redraws of paused video
    // and UI changes. These counts do not establish physical presentation.
    pub fn painted(&mut self, view: &WebView, context: &servo::WindowRenderingContext) {
        self.host_paints = self.host_paints.saturating_add(1);
        self.fixture_pixels(view, context);
    }

    // Explicit loopback fixture only. Sample nine colors from the actual
    // backbuffer just before the swap. No images are saved, and provider
    // windows never enable this path, including the localhost Twitch wrapper.
    fn fixture_pixels(&mut self, view: &WebView, context: &servo::WindowRenderingContext) {
        use servo::RenderingContext;
        let Some((expected, next)) = &mut self.fixture else {
            return;
        };
        let now = Instant::now();
        if now < *next || view.url().as_ref() != Some(expected) || now >= self.start + LIMIT {
            return;
        }
        *next = now + Duration::from_millis(320);
        let size = context.size();
        if !(5..=16384).contains(&size.width) || !(5..=16384).contains(&size.height) {
            return;
        }
        let mut rgb = [[0u8; 3]; 9];
        for (row, y) in [2, 5, 8].into_iter().enumerate() {
            for (col, x) in [2, 5, 8].into_iter().enumerate() {
                let px = (size.width * x / 10) as i32;
                let py = (size.height - 1 - (size.height * y / 10)) as i32;
                let rect =
                    euclid::Box2D::new(euclid::point2(px, py), euclid::point2(px + 1, py + 1));
                let Some(image) = context.read_to_image(rect) else {
                    return;
                };
                rgb[row * 3 + col].copy_from_slice(&image.get_pixel(0, 0).0[..3]);
            }
        }
        let event = json!({"event":"pixels", "width":size.width, "height":size.height,
            "elapsedMs":(now-self.start).as_millis() as u64,"rgb":rgb});
        if writeln!(self.report, "{event}").is_err() {
            self.fixture = None;
        }
    }

    /// Called after Servo has drained its callbacks. Only one asynchronous
    /// evaluation can be pending, even when a document stops responding.
    pub fn poll(&mut self, view: &WebView, servo: &servo::Servo) -> io::Result<Option<Instant>> {
        let now = Instant::now();
        let elapsed = (now - self.start).as_millis() as u64;
        // The opt-in reporter walks heaps and can perturb timings. Request once,
        // well into the run, without stalling the UI while workers respond.
        // The live stream can take several seconds to start. Leave time
        // for optional post-start collections while keeping both modes
        // on the same schedule and five seconds for a reply.
        let report_at = (self.limit.as_millis() as u64).saturating_sub(5_750);
        if self.request_memory && (report_at..report_at + 700).contains(&elapsed) {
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
                    let [responses, bytes] = servo::uncached_stream_counts();
                    let [media_replays, media_bytes] = servo::skipped_media_replay_counts();
                    line["networkBuffers"] = json!({
                        "streamedResponses": responses,
                        "streamedBytes": bytes,
                        "discardedOversizedReplays": servo::discarded_oversized_replays(),
                        "skippedMediaReplays": media_replays,
                        "skippedMediaReplayBytes": media_bytes,
                    });
                    let append = servo_media_gstreamer::append_memory_snapshot();
                    line["appendMemory"] = json!({
                        "retainedBytes": append.retained_bytes,
                        "peakRetainedBytes": append.peak_retained_bytes,
                        "limitBytes": append.limit_bytes,
                        "rejectedAppends": append.rejected_appends,
                    });
                    let [published, acquired, repeated] = servo::native_video_frame_counts();
                    line["nativeFrames"] = json!({
                        "published": published,
                        "acquired": acquired,
                        "repeated": repeated,
                        "hostPaints": self.host_paints,
                    });
                    #[cfg(windows)]
                    if let Some(timing) = servo::native_video_timing_sample() {
                        let [
                            sink_samples,
                            wall_gap_pairs,
                            wall_gap_total_us,
                            wall_gap_max_us,
                            pts_gap_pairs,
                            pts_gap_total_us,
                            pts_gap_max_us,
                            bunched_pairs,
                            publications,
                            replaced_before_acquire,
                            first_lock_attempts,
                            first_lock_failures,
                            first_lock_successes,
                            publish_to_lock_total_us,
                            publish_to_lock_max_us,
                            lock_total_us,
                            lock_max_us,
                            pts_discontinuities,
                        ] = timing;
                        line["nativeVideoTiming"] = json!({
                            "sinkSamples": sink_samples,
                            "wallGapPairs": wall_gap_pairs,
                            "wallGapTotalUs": wall_gap_total_us,
                            "wallGapMaxUs": wall_gap_max_us,
                            "ptsGapPairs": pts_gap_pairs,
                            "ptsGapTotalUs": pts_gap_total_us,
                            "ptsGapMaxUs": pts_gap_max_us,
                            "bunchedPairs": bunched_pairs,
                            "publications": publications,
                            "replacedBeforeAcquire": replaced_before_acquire,
                            "firstLockAttempts": first_lock_attempts,
                            "firstLockFailures": first_lock_failures,
                            "firstLockSuccesses": first_lock_successes,
                            "publishToLockTotalUs": publish_to_lock_total_us,
                            "publishToLockMaxUs": publish_to_lock_max_us,
                            "lockTotalUs": lock_total_us,
                            "lockMaxUs": lock_max_us,
                            "ptsDiscontinuities": pts_discontinuities,
                        });
                    }
                    line["nativeBuffers"] = json!({
                        "d3d11Avc": avc, "d3d11Vp9": vp9, "d3d11Av1": av1,
                        "otherVideo": other, "d3d11Convert": converted
                    });
                    #[cfg(windows)]
                    {
                        let [surfaces, copies, fallback] =
                            servo_media_gstreamer::mse_probe::surface_counts();
                        line["nativeBuffers"]["d3d11Interop"] = json!(surfaces);
                        line["nativeBuffers"]["producerCopies"] =
                            json!(servo_media_gstreamer::mse_probe::producer_copies());
                        line["nativeBuffers"]["surfaceReadbacks"] = json!(copies);
                        line["nativeBuffers"]["interopFallbacks"] = json!(fallback);
                        line["nativeBuffers"]["paddedMappedUploads"] =
                            json!(servo_media_gstreamer::mse_probe::padded_mapped_uploads());
                        let [
                            created,
                            reused,
                            transfer_failures,
                            registration_failures,
                            unlock_failures,
                        ] = servo_media_gstreamer::mse_probe::texture_counts();
                        #[cfg(feature = "angle")]
                        {
                            let [direct, local, fallbacks] =
                                servo_media_gstreamer::mse_probe::angle_texture_counts();
                            line["nativeBuffers"]["angleDirectUnlocks"] = json!(direct);
                            line["nativeBuffers"]["angleLocalCopies"] = json!(local);
                            line["nativeBuffers"]["angleDirectFallbacks"] = json!(fallbacks);
                            line["nativeBuffers"]["angleConverterTextureUnlocks"] = json!(
                                servo_media_gstreamer::mse_probe::angle_converter_texture_unlocks()
                            );
                        }
                        #[cfg(not(feature = "angle"))]
                        {
                            line["nativeBuffers"]["wglDirectImports"] =
                                json!(servo_media_gstreamer::mse_probe::wgl_direct_imports());
                        }
                        line["nativeBuffers"]["createdTextures"] = json!(created);
                        line["nativeBuffers"]["reusedTextures"] = json!(reused);
                        line["nativeBuffers"]["sameFrameHits"] =
                            json!(servo_media_gstreamer::mse_probe::same_frame_hits());
                        line["nativeBuffers"]["failedTransfers"] = json!(transfer_failures);
                        line["nativeBuffers"]["failedRegistrations"] = json!(registration_failures);
                        line["nativeBuffers"]["failedUnlocks"] = json!(unlock_failures);
                        line["transferError"] =
                            json!(servo_media_gstreamer::mse_probe::first_transfer_error());
                    }
                    writeln!(self.report, "{line}")?;
                }
                Err(code) => self.error(elapsed, code)?,
            }
        }
        let deadline = self.start + self.limit;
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
                        Ok(JSValue::String(s)) if s.len() <= 2048 => parse_sample(&s),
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

    #[cfg(windows)]
    pub fn heap_optimization(&mut self, mut event: serde_json::Value) -> io::Result<()> {
        event["elapsedMs"] = json!(self.start.elapsed().as_millis() as u64);
        writeln!(self.report, "{event}")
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

    fn sample_value() -> serde_json::Value {
        json!({
            "mse": true, "mseMp4": true, "mseWebm": false,
            "videoCount": 1, "primary": true, "expectedDocument": true, "blocked": false, "issues": 0,
            "video": {
                "width": 640, "height": 360, "currentTime": 1.25,
                "duration": null, "readyState": 4, "networkState": 1,
                "paused": false, "ended": false, "muted": true, "errorCode": null,
                "bufferedStart": 0.0, "bufferedEnd": 8.5, "unbounded": false, "seeking": false,
                "blobSource": true, "bufferedCount": 1, "totalVideoFrames": null, "droppedVideoFrames": null
            }
        })
    }

    #[test]
    fn report_does_not_forward_arbitrary_page_fields() {
        let mut value = sample_value();
        let sample = parse_sample(&value.to_string()).unwrap();
        assert_eq!(json!(sample), value);
        value["video"]["src"] = json!("unexpected");
        assert!(parse_sample(&value.to_string()).is_err());
    }

    #[test]
    fn report_accepts_only_known_reasons_for_blocked_samples() {
        let mut value = sample_value();
        value["blocked"] = json!(true);
        assert_eq!(json!(parse_sample(&value.to_string()).unwrap()), value);

        for reason in ["ad", "consent", "error", "gate", "dialog"] {
            value["blockedReason"] = json!(reason);
            assert_eq!(json!(parse_sample(&value.to_string()).unwrap()), value);
        }

        value["blockedReason"] = json!("arbitrary page text");
        assert!(matches!(
            parse_sample(&value.to_string()),
            Err("invalid_sample")
        ));
        value["blocked"] = json!(false);
        value["blockedReason"] = json!("ad");
        assert!(matches!(
            parse_sample(&value.to_string()),
            Err("invalid_sample")
        ));
    }
}
