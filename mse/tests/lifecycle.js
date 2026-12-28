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

  buffer.appendWindowStart = 0.1;
  buffer.appendWindowEnd = 2.5;
  buffer.abort();
  t.check(!buffer.updating && buffer.appendWindowStart === 0 &&
    buffer.appendWindowEnd === Infinity, 'Idle abort resets the append window');

  const segmentEnds = [];
  for (const segment of segments.slice(0, 2)) {
    await t.append(buffer, segment);
    const ranges = buffer.buffered;
    t.check(ranges.length > 0, 'Appending a media segment adds a buffered range');
    segmentEnds.push(ranges.end(ranges.length - 1));
  }
  t.check(segmentEnds[1] > segmentEnds[0], 'The second media segment extends the buffered end');
  t.note('append', { segmentEnds });

  // Abort a partial fragment, then append a complete fragment without
  // repeating the initialization segment. No stale append may satisfy it.
  const partial = (await t.bytes(segments[2])).slice(0, 8);
  const aborted = [];
  const remember = event => aborted.push(event.type);
  for (const type of ['updatestart', 'abort', 'updateend', 'update', 'error'])
    buffer.addEventListener(type, remember);
  try {
    buffer.appendBuffer(partial);
    buffer.abort();
    await t.until(() => aborted.includes('updateend'), 'Missing abort completion', 1500);
    t.check(aborted.join(',') === 'updatestart,abort,updateend',
      'Unexpected abort events ' + aborted.join(','));
  } finally {
    for (const type of ['updatestart', 'abort', 'updateend', 'update', 'error'])
      buffer.removeEventListener(type, remember);
  }
  await t.append(buffer, segments[2]);
  const recoveredEnd = buffer.buffered.end(buffer.buffered.length - 1);
  t.check(recoveredEnd > segmentEnds[1], 'Append after abort must extend the buffer');
  await t.update(buffer, () => buffer.remove(0, recoveredEnd + 0.01));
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
    segmentEnds, recoveredEnd, aborted,
    bufferedAfterRemove,
    sourceBuffersAfterRemove,
    sourceCloseObserved,
    readyState: ms.readyState,
  };
}
