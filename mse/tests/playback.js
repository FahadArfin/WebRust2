// Compare two samples of the moving test pattern. Keep only counts in telemetry.
function frameProbe(video) {
  try {
    const canvas = document.createElement("canvas");
    canvas.width = 32;
    canvas.height = 18;
    const context = canvas.getContext("2d");
    if (!context) return () => ({ unavailable: "Canvas 2D" });
    const sample = () => {
      context.drawImage(video, 0, 0, canvas.width, canvas.height);
      return context.getImageData(0, 0, canvas.width, canvas.height).data;
    };
    const first = sample();
    return () => {
      try {
        const last = sample();
        let changedPixels = 0;
        let coloredPixels = 0;
        for (let i = 0; i < last.length; i += 4) {
          const rgb = [last[i], last[i + 1], last[i + 2]];
          if (Math.max(...rgb) - Math.min(...rgb) > 24) coloredPixels++;
          if (rgb.some((channel, j) => Math.abs(channel - first[i + j]) > 12)) changedPixels++;
        }
        return { changedPixels, coloredPixels };
      } catch (error) {
        return { unavailable: String(error) };
      }
    };
  } catch (error) {
    return () => ({ unavailable: String(error) });
  }
}

async function playback(t, key) {
  const { video, ms } = t;
  const keys = key === "multi" ? ["video", "audio"] : [key];
  const events = {
    sourceended: 0,
    loadedmetadata: 0,
    loadeddata: 0,
    playing: 0,
    timeupdate: 0,
    waiting: 0,
  };
  const recordEvent = ({ type }) => { events[type] += 1; };
  const hasFrameCallback = typeof video.requestVideoFrameCallback === "function";
  let frameCallbacks = 0;
  let frameCallbackId;
  let observeFrames = hasFrameCallback;
  const onFrame = () => {
    frameCallbacks += 1;
    if (observeFrames) frameCallbackId = video.requestVideoFrameCallback(onFrame);
  };
  const ranges = (buffered) => Array.from({ length: buffered.length }, (_, i) => [
    buffered.start(i),
    buffered.end(i),
  ]);
  const coversFixture = (buffered, duration) => buffered.some(
    ([start, end]) => start <= 0.25 && end >= duration - 0.4
  );

  ms.addEventListener("sourceended", recordEvent);
  const videoEvents = Object.keys(events).filter((type) => type !== "sourceended");
  for (const type of videoEvents) video.addEventListener(type, recordEvent);

  try {
    const tracks = keys.map((track) => ({
      track,
      fixture: t.files[track],
      sb: t.add(track),
    }));
    for (const { fixture, sb } of tracks) await t.append(sb, fixture.init);
    for (const { fixture, sb } of tracks) {
      for (const filename of fixture.segments) await t.append(sb, filename);
      if (fixture.mime.startsWith("video/webm;")) {
        // Check Opus packet continuity before endOfStream can extend the final range.
        const appended = ranges(sb.buffered);
        t.check(
          appended.length <= 2 && coversFixture(appended, 3.5),
          "Fragmented WebM buffer after appending Opus: " + appended.length + " ranges"
        );
      }
    }

    ms.endOfStream();
    t.check(ms.readyState === "ended", "MediaSource did not enter ended state");
    video.muted = true;
    if (hasFrameCallback) frameCallbackId = video.requestVideoFrameCallback(onFrame);

    let playSettled = false;
    let playError;
    Promise.resolve(video.play()).then(
      () => { playSettled = true; },
      (error) => { playError = error; }
    );
    await t.until(
      () => playError || video.error || (
        playSettled && events.sourceended && events.loadedmetadata &&
        events.loadeddata && events.playing && video.readyState >= 2
      ),
      "Playback did not reach sourceended, loadedmetadata, loadeddata and playing",
      2000
    );
    if (playError) throw playError;
    t.check(!video.error, video.error?.message || "Media playback failed");

    const { videoWidth, videoHeight, duration } = video;
    t.check(videoWidth > 0 && videoHeight > 0, "Video dimensions are missing");
    t.check(Number.isFinite(duration) && duration >= 2.5, "Media duration is incomplete");

    const buffered = ranges(video.buffered);
    t.check(coversFixture(buffered, duration), "Media element lacks a continuous fixture range");
    const sourceBuffers = Object.fromEntries(tracks.map(({ track, sb }) => {
      const trackRanges = ranges(sb.buffered);
      t.check(coversFixture(trackRanges, duration), "Incomplete buffered range for " + track);
      return [track, trackRanges];
    }));

    const readFrames = frameProbe(video);
    const startCallbacks = frameCallbacks;
    const startTime = video.currentTime;
    const startWallTime = performance.now();
    const startTimeUpdates = events.timeupdate;
    await t.until(
      () => video.error || (
        performance.now() - startWallTime >= 250 &&
        video.currentTime - startTime >= 0.18 &&
        events.timeupdate > startTimeUpdates
      ),
      "Media clock and timeupdate did not advance during playback",
      1500
    );
    t.check(!video.error, video.error?.message || "Media playback failed");
    const endTime = video.currentTime;

    return {
      duration,
      videoWidth,
      videoHeight,
      buffered,
      sourceBuffers,
      startTime,
      endTime,
      mediaDelta: endTime - startTime,
      elapsedMs: performance.now() - startWallTime,
      events,
      frameCallbacks: hasFrameCallback ? frameCallbacks - startCallbacks : null,
      canvas: readFrames(),
    };
  } finally {
    observeFrames = false;
    if (frameCallbackId !== undefined && typeof video.cancelVideoFrameCallback === "function") {
      video.cancelVideoFrameCallback(frameCallbackId);
    }
    for (const type of videoEvents) video.removeEventListener(type, recordEvent);
    ms.removeEventListener("sourceended", recordEvent);
  }
}
