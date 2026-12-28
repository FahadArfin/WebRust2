async function negative(t) {
  const { ms } = t;
  const unsupportedMime = 'application/x-astra-mse-unsupported';
  const exceptions = {};

  function expectException(label, name, operation) {
    try {
      operation();
    } catch (error) {
      const expectedClass = name === 'TypeError' ? TypeError : DOMException;
      t.check(error instanceof expectedClass && error.name === name,
        `${label} threw ${error?.name ?? String(error)}, expected ${name}`);
      exceptions[label] = error.name;
      return;
    }
    t.check(false, `${label} did not throw ${name}`);
  }

  const unsupportedReported = MediaSource.isTypeSupported(unsupportedMime);
  t.check(unsupportedReported === false, 'Unsupported MIME type was reported as supported');
  expectException('addSourceBuffer with unsupported MIME', 'NotSupportedError',
    () => ms.addSourceBuffer(unsupportedMime));
  expectException('addSourceBuffer with empty MIME', 'TypeError', () => ms.addSourceBuffer(''));
  expectException('negative MediaSource duration', 'TypeError', () => { ms.duration = -1; });
  t.check(ms.sourceBuffers.length === 0, 'Rejected addSourceBuffer calls changed the buffer list');

  const sb = t.add('video');
  expectException('negative appendWindowStart', 'TypeError', () => { sb.appendWindowStart = -1; });
  expectException('empty append window', 'TypeError', () => { sb.appendWindowEnd = sb.appendWindowStart; });
  t.check(sb.appendWindowStart === 0 && sb.appendWindowEnd === Infinity,
    'Invalid append window values changed the append window');

  const init = await t.bytes(t.files.video.init);
  const firstSegment = await t.bytes(t.files.video.segments[0]);
  await t.update(sb, () => {
    sb.appendBuffer(init);
    t.check(sb.updating, 'appendBuffer did not synchronously set updating');
    expectException('appendBuffer during append', 'InvalidStateError', () => sb.appendBuffer(firstSegment));
    expectException('remove during append', 'InvalidStateError', () => sb.remove(0, 1));
    expectException('endOfStream during append', 'InvalidStateError', () => ms.endOfStream());
  });

  await t.update(sb, () => sb.appendBuffer(firstSegment));
  const recoveredRanges = sb.buffered.length;
  t.check(!sb.updating && recoveredRanges > 0 && ms.readyState === 'open',
    'The valid segment failed to append after rejected concurrent operations');
  expectException('remove with negative start', 'TypeError', () => sb.remove(-1, 1));
  expectException('remove with empty range', 'TypeError', () => sb.remove(0, 0));
  t.check(!sb.updating && sb.buffered.length === recoveredRanges,
    'Rejected removal changed the buffer state');

  ms.removeSourceBuffer(sb);
  t.check(ms.sourceBuffers.length === 0, 'Removed SourceBuffer is still in the list');
  expectException('removeSourceBuffer on detached buffer', 'NotFoundError', () => ms.removeSourceBuffer(sb));
  expectException('appendBuffer on detached buffer', 'InvalidStateError', () => sb.appendBuffer(init));
  expectException('remove on detached buffer', 'InvalidStateError', () => sb.remove(0, 1));
  expectException('abort on detached buffer', 'InvalidStateError', () => sb.abort());
  expectException('buffered on detached buffer', 'InvalidStateError', () => sb.buffered);

  const evidence = { unsupportedMime, unsupportedReported, exceptions, recoveredRanges };
  t.note('negative MSE cases', evidence);
  return evidence;
}
