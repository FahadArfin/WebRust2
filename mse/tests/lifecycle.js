async function lifecycle(t) {
  const { ms, url, video } = t;
  const { init, segments } = t.files.video;

  t.check(ms.readyState === 'open', 'MediaSource is open after attachment');
  t.check(ms.sourceBuffers.length === 0, 'MediaSource starts without SourceBuffers');
  t.check(segments.length >= 2, 'Fixture has multiple media segments');

  URL.revokeObjectURL(url);
  t.check(ms.readyState === 'open', 'Revoking the URL keeps the attached MediaSource open');

  const buffer = t.add('video');
  t.check(ms.sourceBuffers.length === 1, 'Adding a SourceBuffer updates sourceBuffers');
  t.check(ms.sourceBuffers[0] === buffer, 'sourceBuffers contains the new SourceBuffer');

  await t.append(buffer, init);
  t.check(buffer.buffered.length === 0, 'The initialization segment buffers no media');

  const segmentEnds = [];
  for (const segment of segments.slice(0, 2)) {
    await t.append(buffer, segment);
    const ranges = buffer.buffered;
    t.check(ranges.length > 0, 'Appending a media segment adds a buffered range');
    segmentEnds.push(ranges.end(ranges.length - 1));
  }
  t.check(segmentEnds[1] > segmentEnds[0], 'The second media segment extends the buffered end');
  t.note('append', { segmentEnds });

  await t.update(buffer, () => buffer.remove(0, segmentEnds[1] + 0.01));
  const bufferedAfterRemove = buffer.buffered.length;
  t.check(bufferedAfterRemove === 0, 'Removing the buffered interval empties the SourceBuffer');

  ms.removeSourceBuffer(buffer);
  const sourceBuffersAfterRemove = ms.sourceBuffers.length;
  t.check(sourceBuffersAfterRemove === 0, 'removeSourceBuffer clears the sourceBuffers list');
  t.check(ms.activeSourceBuffers.length === 0, 'removeSourceBuffer clears activeSourceBuffers');
  t.check(ms.readyState === 'open', 'Removing the SourceBuffer keeps the MediaSource open');

  let sourceCloseObserved = false;
  ms.addEventListener('sourceclose', () => {
    sourceCloseObserved = true;
  }, { once: true });
  video.removeAttribute('src');
  video.load();
  await t.until(() => sourceCloseObserved, 'Detaching the media element fires sourceclose', 2000);
  t.check(ms.readyState === 'closed', 'The MediaSource is closed after detaching');

  return {
    revokedWhileAttached: true,
    segmentEnds,
    bufferedAfterRemove,
    sourceBuffersAfterRemove,
    sourceCloseObserved,
    readyState: ms.readyState,
  };
}
