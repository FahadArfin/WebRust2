async function appendMemory(t) {
  const firstSegment = t.files.video.segments[0];
  const rejectedBytes = 1024 * 1024 + 1;
  let tested = false;
  const evidence = await playback({
    ...t,
    async append(buffer, filename) {
      if (filename === firstSegment) {
        let error;
        try {
          buffer.appendBuffer(new Uint8Array(rejectedBytes));
        } catch (failure) {
          error = failure;
        }
        t.check(error instanceof DOMException && error.name === 'QuotaExceededError',
          'The opted-in append budget did not reject 1 MiB + 1 byte');
        t.check(!buffer.updating && !t.video.error && t.ms.readyState === 'open',
          'The rejected append changed the active media source');
        tested = true;
      }
      await t.append(buffer, filename);
    },
  }, 'video');
  t.check(tested, 'No media append exercised the opted-in limit');
  return { ...evidence, rejectedBytes };
}
