'use strict';

// Load this script first so syntax errors in case scripts still reach the runner.
let posts = Promise.resolve();
function report(event) {
  posts = posts.then(async () => {
    const response = await fetch('report', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(event),
    });
    if (!response.ok) throw new Error('Telemetry HTTP ' + response.status);
  });
  return posts;
}
window.addEventListener('error', e => {
  report({ type: 'script-error', message: e.message, line: e.lineno, column: e.colno });
});
window.addEventListener('unhandledrejection', e => {
  report({ type: 'script-error', message: String(e.reason) });
});

function failure(category, message) {
  return Object.assign(new Error(message), { category });
}
function check(ok, message) {
  if (!ok) throw failure('assertion', message);
}
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
async function until(predicate, message, timeoutMs) {
  const start = performance.now();
  while (!predicate()) {
    if (performance.now() - start >= timeoutMs) throw failure('timeout', message);
    await sleep(10);
  }
}

async function bytes(filename) {
  const response = await fetch(filename);
  if (!response.ok) throw failure('fixture', filename + ' HTTP ' + response.status);
  return response.arrayBuffer();
}

async function runCase(name, files) {
  const note = (label, details) => report({ type: 'progress', name, label, details });
  const video = document.createElement('video');
  video.muted = true;
  video.preload = 'auto';
  const ms = new MediaSource();
  check(ms.readyState === 'closed', 'Initial MediaSource state must be closed');
  let url;
  try {
    url = URL.createObjectURL(ms);
  } catch (error) {
    throw failure('unsupported', 'MediaSource object URL: ' + error);
  }
  check(typeof url === 'string' && url.startsWith('blob:'), 'Invalid MediaSource object URL');
  const updates = [];
  function add(key) {
    const mime = files[key].mime;
    if (!MediaSource.isTypeSupported(mime)) throw failure('unsupported', mime);
    const buffer = ms.addSourceBuffer(mime);
    if (typeof buffer.appendBuffer !== 'function' || typeof buffer.remove !== 'function') {
      throw failure('unsupported', 'Missing SourceBuffer methods');
    }
    return buffer;
  }

  async function update(sb, action, label = 'update') {
    const sequence = [];
    const record = event => sequence.push(event.type);
    const types = ['updatestart', 'update', 'error', 'abort', 'updateend'];
    for (const type of types) sb.addEventListener(type, record);
    try {
      action();
      check(sb.updating, label + ' did not enter updating state');
      await until(() => sequence.includes('updateend'), label + ' missing updateend', 1500);
      check(!sb.updating, label + ' still updating after updateend');
      check(sequence.join(',') === 'updatestart,update,updateend',
        label + ' unexpected events: ' + sequence.join(','));
      updates.push(label);
    } finally {
      for (const type of types) sb.removeEventListener(type, record);
    }
  }
  async function append(sb, filename) {
    const data = await bytes(filename);
    await update(sb, () => sb.appendBuffer(data), filename);
  }

  try {
    document.body.appendChild(video);
    let opened = false;
    ms.addEventListener('sourceopen', () => { opened = true; }, { once: true });
    video.src = url;
    await until(() => opened || video.error, 'Missing sourceopen', 2000);
    if (video.error) throw failure('media', 'Attachment error ' + video.error.code);
    check(ms.readyState === 'open', 'MediaSource state after sourceopen');
    note('sourceopen');
    const t = { files, video, url, ms, add, append, bytes, check, note, until, update };
    let test = playback;
    if (name === 'lifecycle') test = lifecycle;
    if (name === 'negative') test = negative;
    if (name === 'back-buffer' || name === 'back-buffer-control') test = backBuffer;
    if (name === 'append-memory') test = appendMemory;
    return { updates, evidence: await test(t, name) };
  } catch (error) {
    note('failure context', {
      updates, state: ms.readyState, mediaError: video.error?.code, currentTime: video.currentTime,
      readyState: video.readyState, dimensions: [video.videoWidth, video.videoHeight],
      duration: String(video.duration), sourceDuration: String(ms.duration),
      buffered: Array.from({ length: video.buffered.length }, (_, i) =>
        [video.buffered.start(i), video.buffered.end(i)]),
    });
    throw error;
  } finally {
    video.pause();
    video.removeAttribute('src');
    video.load();
    video.remove();
    URL.revokeObjectURL(url);
  }
}

async function runSuite(cases, files) {
  await report({ type: 'boot', cases });
  const missing = [];
  if (typeof MediaSource !== 'function') {
    missing.push('MediaSource');
  } else {
    if (typeof MediaSource.isTypeSupported !== 'function') missing.push('isTypeSupported');
    for (const method of ['addSourceBuffer', 'removeSourceBuffer', 'endOfStream']) {
      if (typeof MediaSource.prototype[method] !== 'function') missing.push(method);
    }
  }
  if (typeof URL.createObjectURL !== 'function') missing.push('createObjectURL');
  if (typeof URL.revokeObjectURL !== 'function') missing.push('revokeObjectURL');
  if (missing.length) {
    await report({ type: 'unsupported', missing });
    return;
  }
  for (const name of cases) {
    await report({ type: 'start', name });
    try {
      const result = await runCase(name, files);
      await report({ type: 'result', name, status: 'pass', ...result });
    } catch (error) {
      const category = error.category || (error instanceof DOMException ? 'dom' : 'script-error');
      await report({ type: 'result', name, status: 'fail', category, message: String(error) });
    }
  }
  await report({ type: 'done' });
}
