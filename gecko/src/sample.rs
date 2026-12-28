use serde_json::{json, Value};

pub fn script(website: &str, muted: bool) -> String {
    format!(
        "const expected = {}; const muted = {};\n{}",
        json!(website),
        muted,
        SCRIPT
    )
}

const SCRIPT: &str = r#"
if (window !== window.top || location.href !== expected) {
    return {expected_document: false};
}

const youtube = location.origin === 'https://www.youtube.com';
if (!youtube && location.origin !== 'https://www.twitch.tv') {
    return {expected_document: false};
}

const blockers = youtube
    ? 'ytd-consent-bump-v2-lightbox, #movie_player.ad-showing, #movie_player.ad-interrupting, ' +
      '.ytp-ad-player-overlay, .ytp-ad-player-overlay-instream-info, .ytp-error, ' +
      'ytd-enforcement-message-view-model, ytd-player-error-message-renderer'
    : '[data-a-target="video-ad-label"], [data-a-target="player-overlay-content-gate"], ' +
      '[data-a-target="player-overlay-mature"], [data-a-target="content-classification-gate"], ' +
      '[data-a-target="player-overlay-error-message"], [data-test-selector="ad-banner-default-text"]';

function visible(element) {
    const style = getComputedStyle(element);
    const rect = element.getBoundingClientRect();
    return style.display !== 'none' && style.visibility === 'visible' &&
        Number(style.opacity) > 0 && rect.width > 0 && rect.height > 0;
}

const blocked = Array.from(document.querySelectorAll(
    blockers + ', [role="dialog"], [role="alertdialog"], dialog[open], [aria-modal="true"]'
)).some(visible);
const evidence = {
    expected_document: true,
    has_video: false,
    blocked,
    mse_available: typeof MediaSource === 'function' &&
        typeof MediaSource.isTypeSupported === 'function'
};
if (blocked) return evidence;

const videos = Array.from(document.querySelectorAll(youtube
    ? '#movie_player video.html5-main-video'
    : '.video-player video, [data-a-target="video-player"] video'))
    .filter(visible);
if (videos.length !== 1) return evidence;
const video = videos[0];
const quality = typeof video.getVideoPlaybackQuality === 'function'
    ? video.getVideoPlaybackQuality() : null;

// Keep the element and retry state in the WebDriver sandbox for this document.
const sampling = globalThis.__webrust2Sampling ??= {
    nextId: 0,
    elements: new WeakMap(),
    attempts: 0,
    lastAttempt: -Infinity,
    pending: false
};
const source = video.currentSrc;
const sourceObject = video.srcObject;
let state = sampling.elements.get(video);
if (!state) {
    state = {id: ++sampling.nextId, generation: 0, source, sourceObject};
    sampling.elements.set(video, state);
    video.addEventListener('emptied', () => { state.generation += 1; });
    video.addEventListener('seeking', () => { state.generation += 1; });
}
if (state.source !== source || state.sourceObject !== sourceObject) {
    state.source = source;
    state.sourceObject = sourceObject;
    state.generation += 1;
}
const now = performance.now();

if (muted && !video.muted) video.muted = true;

// Request muted playback directly from the site player only when ready.
if (muted && video.paused && !video.ended && !video.seeking &&
    video.muted && video.readyState >= 2 && !sampling.pending &&
    sampling.attempts < 3 && now - sampling.lastAttempt >= 3000) {
    sampling.attempts += 1;
    sampling.lastAttempt = now;
    sampling.pending = true;
    try {
        Promise.resolve(video.play()).then(
            () => { sampling.pending = false; },
            () => { sampling.pending = false; }
        );
    } catch (_) {
        sampling.pending = false;
    }
}

return Object.assign(evidence, {
    has_video: true,
    document_identity: performance.timeOrigin,
    video_identity: state.id,
    load_generation: state.generation,
    sample_time_seconds: now / 1000,
    media_time_seconds: video.currentTime,
    playback_rate: video.playbackRate,
    paused: video.paused,
    seeking: video.seeking,
    ended: video.ended,
    ready_state: video.readyState,
    width: video.videoWidth,
    height: video.videoHeight,
    total_frames: quality ? quality.totalVideoFrames : null,
    dropped_frames: quality ? quality.droppedVideoFrames : null,
    has_source: Boolean(source || sourceObject),
    blob_source: source.startsWith('blob:' + location.origin + '/'),
    media_source_object: Boolean(sourceObject && evidence.mse_available &&
        sourceObject instanceof MediaSource)
});
"#;

const SAFE_INTEGER: u64 = 9_007_199_254_740_991;

#[derive(Clone, Copy)]
struct Measurement {
    document: f64,
    video: u64,
    generation: u64,
    timestamp: f64,
    position: f64,
    rate: f64,
    total: u64,
    dropped: u64,
    size: (u64, u64),
}

impl Measurement {
    fn advances_from(self, previous: Self) -> bool {
        if self.document != previous.document
            || self.video != previous.video
            || self.generation != previous.generation
            || self.size != previous.size
            || self.total < previous.total
            || self.dropped < previous.dropped
            || (self.rate - previous.rate).abs() > 0.01
        {
            return false;
        }

        let elapsed = self.timestamp - previous.timestamp;
        let advance = self.position - previous.position;
        let displayed =
            (self.total - self.dropped).saturating_sub(previous.total - previous.dropped);
        (0.1..=10.0).contains(&elapsed)
            && advance >= 0.1
            && advance <= elapsed * self.rate * 1.5 + 0.25
            && displayed >= 2
            && self.total - previous.total <= (elapsed * 1000.0).ceil() as u64
    }
}

#[derive(Default)]
pub struct Tracker {
    previous: Option<Measurement>,
}

impl Tracker {
    pub fn observe(&mut self, raw: Value) -> Result<(Value, bool), String> {
        let previous = self.previous.take();
        let expected = flag(&raw, "expected_document")?;
        if !expected {
            return Ok((json!({"expected_document": false}), false));
        }

        let has_video = flag(&raw, "has_video")?;
        let blocked = flag(&raw, "blocked")?;
        let mse_available = flag(&raw, "mse_available")?;
        let mut clean = json!({
            "expected_document": true,
            "has_video": has_video,
            "blocked": blocked,
            "mse_available": mse_available
        });
        if blocked || !has_video {
            return Ok((clean, false));
        }

        let document = number(&raw, "document_identity", 1.0, SAFE_INTEGER as f64)?;
        let video = integer(&raw, "video_identity", 1, SAFE_INTEGER)?;
        let generation = integer(&raw, "load_generation", 0, SAFE_INTEGER)?;
        let timestamp = number(&raw, "sample_time_seconds", 0.0, SAFE_INTEGER as f64)?;
        let position = number(&raw, "media_time_seconds", 0.0, SAFE_INTEGER as f64)?;
        let rate = number(&raw, "playback_rate", -16.0, 16.0)?;
        let paused = flag(&raw, "paused")?;
        let seeking = flag(&raw, "seeking")?;
        let ended = flag(&raw, "ended")?;
        let ready = integer(&raw, "ready_state", 0, 4)?;
        let width = integer(&raw, "width", 0, 32768)?;
        let height = integer(&raw, "height", 0, 32768)?;
        let total = optional_frames(&raw, "total_frames")?;
        let dropped = optional_frames(&raw, "dropped_frames")?;
        let has_source = flag(&raw, "has_source")?;
        let blob_source = flag(&raw, "blob_source")?;
        let media_source_object = flag(&raw, "media_source_object")?;

        if !matches!((total, dropped), (Some(t), Some(d)) if d <= t)
            && (total.is_some() || dropped.is_some())
        {
            return Err("inconsistent video frame counters".into());
        }
        if (blob_source || media_source_object) && !has_source
            || media_source_object && !mse_available
        {
            return Err("inconsistent video source evidence".into());
        }

        clean["sample_time_seconds"] = json!(timestamp);
        clean["media_time_seconds"] = json!(position);
        clean["playback_rate"] = json!(rate);
        clean["paused"] = json!(paused);
        clean["seeking"] = json!(seeking);
        clean["ended"] = json!(ended);
        clean["ready_state"] = json!(ready);
        clean["width"] = json!(width);
        clean["height"] = json!(height);
        if let (Some(total), Some(dropped)) = (total, dropped) {
            clean["total_frames"] = json!(total);
            clean["dropped_frames"] = json!(dropped);
        }
        clean["has_source"] = json!(has_source);
        clean["blob_source"] = json!(blob_source);
        clean["media_source_object"] = json!(media_source_object);

        if let (Some(total), Some(dropped)) = (total, dropped) {
            if has_source
                && !paused
                && !seeking
                && !ended
                && ready >= 2
                && width > 0
                && height > 0
                && rate > 0.0
            {
                let current = Measurement {
                    document,
                    video,
                    generation,
                    timestamp,
                    position,
                    rate,
                    total,
                    dropped,
                    size: (width, height),
                };
                self.previous = Some(current);
                return Ok((
                    clean,
                    previous.is_some_and(|older| current.advances_from(older)),
                ));
            }
        }

        Ok((clean, false))
    }
}

fn flag(raw: &Value, field: &str) -> Result<bool, String> {
    raw[field]
        .as_bool()
        .ok_or_else(|| format!("invalid {field}"))
}

fn integer(raw: &Value, field: &str, min: u64, max: u64) -> Result<u64, String> {
    raw[field]
        .as_u64()
        .filter(|value| (min..=max).contains(value))
        .ok_or_else(|| format!("invalid {field}"))
}

fn number(raw: &Value, field: &str, min: f64, max: f64) -> Result<f64, String> {
    raw[field]
        .as_f64()
        .filter(|value| value.is_finite() && (min..=max).contains(value))
        .ok_or_else(|| format!("invalid {field}"))
}

fn optional_frames(raw: &Value, field: &str) -> Result<Option<u64>, String> {
    if raw.get(field).is_some_and(Value::is_null) {
        return Ok(None);
    }
    integer(raw, field, 0, SAFE_INTEGER).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn measure(second: f64, total: u64) -> Value {
        json!({
            "expected_document": true,
            "has_video": true,
            "blocked": false,
            "mse_available": true,
            "document_identity": 1_800_000_000_000u64,
            "video_identity": 1,
            "load_generation": 0,
            "sample_time_seconds": second,
            "media_time_seconds": second,
            "playback_rate": 1,
            "paused": false,
            "seeking": false,
            "ended": false,
            "ready_state": 4,
            "width": 1920,
            "height": 1080,
            "total_frames": total,
            "dropped_frames": 0,
            "has_source": true,
            "blob_source": true,
            "media_source_object": false,
            "unsolicited": "https://example.invalid/private"
        })
    }

    #[test]
    fn requires_advancing_media_time_and_displayed_frames() {
        let mut tracker = Tracker::default();
        let (clean, proven) = tracker.observe(measure(0.0, 10)).unwrap();
        assert!(!proven);
        assert!(clean.get("unsolicited").is_none());
        assert!(clean.get("document_identity").is_none());
        assert!(!tracker.observe(measure(1.0, 10)).unwrap().1);
        assert!(tracker.observe(measure(2.0, 40)).unwrap().1);
        let mut dropped = measure(3.0, 70);
        dropped["dropped_frames"] = json!(30);
        assert!(!tracker.observe(dropped).unwrap().1);
    }

    #[test]
    fn quality_changes_start_a_new_measurement_window() {
        let mut tracker = Tracker::default();
        tracker.observe(measure(0.0, 30)).unwrap();
        let mut changed = measure(1.0, 60);
        changed["width"] = json!(1280);
        changed["height"] = json!(720);
        assert!(!tracker.observe(changed).unwrap().1);
    }

    #[test]
    fn rejects_discontinuities_and_invalid_samples() {
        let mut tracker = Tracker::default();
        assert!(!tracker.observe(measure(0.0, 0)).unwrap().1);
        let mut replacement = measure(1.0, 30);
        replacement["video_identity"] = json!(2);
        assert!(!tracker.observe(replacement).unwrap().1);
        let mut invalid = measure(2.0, 60);
        invalid["media_time_seconds"] = json!("NaN");
        assert!(tracker.observe(invalid).is_err());
        assert!(!tracker.observe(measure(3.0, 90)).unwrap().1);
        let mut seek = measure(4.0, 120);
        seek["media_time_seconds"] = json!(400.0);
        assert!(!tracker.observe(seek).unwrap().1);
    }

    #[test]
    fn blocks_cross_document_and_blocked_playback() {
        let mut tracker = Tracker::default();
        assert!(!tracker.observe(measure(0.0, 0)).unwrap().1);
        let mut blocked = measure(1.0, 30);
        blocked["blocked"] = json!(true);
        assert!(!tracker.observe(blocked).unwrap().1);
        assert!(!tracker.observe(measure(2.0, 60)).unwrap().1);
        let redirect = json!({"expected_document": false, "url": "private"});
        assert_eq!(
            tracker.observe(redirect).unwrap(),
            (json!({"expected_document": false}), false)
        );
        assert!(!tracker.observe(measure(3.0, 90)).unwrap().1);
    }
}
