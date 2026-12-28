// SPDX-License-Identifier: MPL-2.0
// A diagnostic bit mask, never a transcript. A document can modify the
// data and no capability or privilege depends on this value.
(() => {
    if (self !== top) return;
    const categories = [
        /media.?source|source.?buffer/i, /codec|demux|decode|canplay/i,
        /worker/i, /indexed.?db/i, /resizeobserver|intersectionobserver/i,
        /webgl|offscreencanvas/i, /shadowroot|customelement/i,
        /content security policy|securityerror|access denied/i,
        /is not a function/i, /not defined/i, /is undefined/i,
        /not supported|notsupported/i, /networkerror|failed to fetch/i,
        /module|importmap/i, /webassembly/i, /abort/i,
        /audio.?context|audioworklet/i, /quota/i, /syntaxerror/i, /wasm/i,
        /cryptosubtle|subtlecrypto/i, /mediasession|mediametadata/i,
        /requestvideoframecallback/i, /textdecoder|compressionstream/i,
    ];
    const record = value => {
        if (typeof value !== 'string') return;
        const message = value.slice(0, 512);
        let errors = 0;
        for (let i = 0; i < categories.length; i++) {
            if (categories[i].test(message)) errors |= (1 << i);
        }
        self.__wr2ProbeIssues = (self.__wr2ProbeIssues | (errors || (1 << 24))) >>> 0;
    };
    self.addEventListener('error', e => record(e.message));
    self.addEventListener('unhandledrejection', e => record(e.reason?.message));
})();
