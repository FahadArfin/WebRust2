// SPDX-License-Identifier: MPL-2.0
// Only the probe installs this listener. Exchange a bounded, typed media
// sample between the official player frame and its own loopback wrapper.
(() => {
    const wrapper = __WRAPPER__;
    const player = __PLAYER__;
    if (self === top) {
        if (location.href !== wrapper) return;
        let sample;
        let received = -Infinity;
        addEventListener('message', event => {
            const frame = document.getElementById('twitch-player');
            if (!frame || frame.src !== player || event.source !== frame.contentWindow ||
                event.origin !== 'https://player.twitch.tv' ||
                typeof event.data !== 'string' || event.data.length > 2070 ||
                !event.data.startsWith('webrust2:')) return;
            sample = event.data.slice(9);
            received = performance.now();
        });
        window.__wr2ReadSample = () => {
            const frame = document.getElementById('twitch-player');
            return frame?.src === player && performance.now() - received < 1500 ? sample : undefined;
        };
        return;
    }
    // Bind the script to the initial player document. During startup Twitch
    // updates ancillary query fields with history.replaceState. Continue only
    // while the original media ID, path, origin and unique parent remain.
    if (location.origin !== 'https://player.twitch.tv' || location.href !== player ||
        parent !== top) return;
    const parentOrigin = new URL(wrapper).origin;
    const initial = new URL(player);
    const samePlayer = () => {
        const current = new URL(location.href);
        if (current.origin !== initial.origin || current.pathname !== initial.pathname ||
            current.username || current.password || current.hash || parent !== top) return false;
        for (const key of ['parent', 'channel', 'video', 'collection', 'clip']) {
            const actual = current.searchParams.getAll(key);
            const expected = initial.searchParams.getAll(key);
            if (actual.length !== expected.length || actual.length > 1 ||
                actual[0] !== expected[0]) return false;
        }
        return true;
    };
    setInterval(() => {
        if (!samePlayer()) return;
        const sample = __READ_FRAME__;
        if (typeof sample === 'string' && sample.length <= 2048) {
            parent.postMessage('webrust2:' + sample, parentOrigin);
        }
    }, 400);
})();
