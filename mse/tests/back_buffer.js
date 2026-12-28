async function backBuffer(t, name) {
  const { video } = t;
  const { init, segments } = t.files.video;
  const buffer = t.add('video');
  const trim = name === 'back-buffer';
  const tolerance = 0.18;

  function snapshot(end) {
    const source = buffer.buffered;
    const media = video.buffered;
    const time = video.currentTime;
    t.check(!video.error && source.length === 1 && media.length === 1,
      'Expected one continuous playable interval');
    const start = source.start(0);
    t.check(Math.abs(start - media.start(0)) <= tolerance &&
      Math.abs(source.end(0) - end) <= tolerance &&
      Math.abs(media.end(0) - end) <= tolerance &&
      start <= time + tolerance && time < end,
      'Buffered ranges must agree, contain the playhead and reach ' + end);
    return { time, start, end: source.end(0) };
  }

  await t.append(buffer, init);
  for (const segment of segments.slice(0, 12)) await t.append(buffer, segment);
  const initial = snapshot(12);
  t.check(initial.start <= tolerance, 'Pruned media before playback');
  t.note('initial buffer', initial);

  let playError;
  video.play().catch(error => { playError = error; });
  async function playTo(time, timeout) {
    await t.until(() => playError || video.error || video.currentTime >= time,
      'Playback did not reach ' + time, timeout);
    if (playError) throw playError;
    t.check(!video.error && !video.paused && !video.seeking,
      'Playback must stay active without seeking');
  }

  const evictions = [];
  for (const [index, time] of [[12, 8.6], [13, 11.3]]) {
    await playTo(time, index === 12 ? 12000 : 4500);
    const before = snapshot(index);
    const last = evictions.at(-1)?.after ?? initial;
    t.check(Math.abs(before.start - last.start) <= tolerance,
      'Unexpected eviction without a new append');

    await t.append(buffer, segments[index]);
    const after = snapshot(index + 1);
    t.note('steady playback append', { before, after });
    if (trim) {
      // One-second random access groups may straddle the six-second cutoff.
      t.check(after.start >= before.start + 0.85 &&
        after.start >= before.time - 7 - tolerance &&
        after.start <= after.time - 6 + tolerance,
        'Append did not trim complete played groups within the back window');
    } else {
      t.check(after.start <= tolerance, 'Quota-only mode pruned a below-quota fixture');
    }
    evictions.push({ before, after });
  }

  const startTime = video.currentTime;
  const startWallTime = performance.now();
  const readFrames = frameProbe(video);
  await playTo(13.35, 3500);
  const finish = snapshot(14);
  t.check(Math.abs(finish.start - evictions.at(-1).after.start) <= tolerance,
    'Buffered start changed after the final append');
  return {
    initial, evictions, finish, startTime, endTime: finish.time,
    mediaDelta: finish.time - startTime, elapsedMs: performance.now() - startWallTime,
    videoWidth: video.videoWidth, videoHeight: video.videoHeight,
    buffered: [[finish.start, finish.end]], canvas: readFrames(),
  };
}
