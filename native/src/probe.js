// SPDX-License-Identifier: MPL-2.0
(() => {
    if (!__CHILD__ && self !== top) return JSON.stringify(null);
    if (!__CHILD__ && location.href === __EXPECTED__ &&
        typeof self.__wr2ReadSample === 'function') {
        const child = self.__wr2ReadSample();
        if (typeof child === 'string') return child;
    }
    const mse = typeof MediaSource === 'function';
    const supports = type => mse && typeof MediaSource.isTypeSupported === 'function' &&
        MediaSource.isTypeSupported(type);
    const mseMp4 = supports('video/mp4; codecs="avc1.42E01E, mp4a.40.2"');
    const mseWebm = supports('video/webm; codecs="vp9, opus"');
    const expected = new URL(__EXPECTED__);
    const youtube = expected.hostname === 'www.youtube.com';
    const twitch = expected.hostname === 'www.twitch.tv' ||
        (__CHILD__ && expected.hostname === 'player.twitch.tv');
    const expectedDocument = (youtube || twitch) && location.origin === expected.origin &&
        location.pathname === expected.pathname && (!__CHILD__ || samePlayer()) &&
        (!youtube || expected.pathname.startsWith('/embed/') ||
            new URL(location.href).searchParams.get('v') === expected.searchParams.get('v'));
    const videos = document.getElementsByTagName('video');
    const videoCount = videos.length;
    const visible = node => {
        const rect = node.getBoundingClientRect();
        const style = getComputedStyle(node);
        return style.display !== 'none' && style.visibility === 'visible' &&
            Number(style.opacity) > 0 && rect.width > 0 && rect.height > 0;
    };
    const blockers = youtube ? [
        ['consent', 'ytd-consent-bump-v2-lightbox'],
        ['ad', '#movie_player.ad-showing, #movie_player.ad-interrupting, .ytp-ad-player-overlay'],
        ['error', '.ytp-error, ytd-player-error-message-renderer'],
        ['gate', 'ytd-enforcement-message-view-model'],
    ] : [
        ['ad', '[data-a-target="video-ad-label"], [data-test-selector="ad-banner-default-text"]'],
        ['error', '[data-a-target="player-overlay-error-message"]'],
        ['gate', '[data-a-target="player-overlay-content-gate"], [data-a-target="player-overlay-mature"], ' +
            '[data-a-target="content-classification-gate"]'],
    ];
    // Prefer provider markers when the same UI also matches a generic dialog.
    blockers.push(['dialog', '[role="dialog"], [role="alertdialog"], dialog[open], [aria-modal="true"]']);
    const visibleBlockers = Array.from(document.querySelectorAll(
        blockers.map(([, selector]) => selector).join(', ')
    )).filter(visible);
    const blocked = visibleBlockers.length > 0;
    const blockedReason = blockers.find(([, selector]) =>
        visibleBlockers.some(node => node.matches(selector)))?.[0];
    const candidates = Array.from(document.querySelectorAll(youtube
        ? '#movie_player video.html5-main-video'
        : __CHILD__ ? 'video' : '.video-player video, [data-a-target="video-player"] video')).filter(visible);
    const primary = candidates.length === 1;
    const element = primary ? candidates[0] : videos[0];
    let video = null;
    if (element) {
        if (__MUTE__) element.muted = true;
        // An embedded channel can wait for Play before requesting its first
        // segment. Exercise only that specific provider control in muted probes.
        if (__CHILD__ && __MUTE__ && primary && expectedDocument && !blocked &&
            element.muted && element.paused && element.readyState === 0 &&
            !element.ended && !element.seeking && performance.now() >= 2300 &&
            !self.__wr2ProbedPlay) {
            const play = document.querySelector(
                'button[data-a-target="player-play-pause-button"]');
            if (play && !play.disabled && visible(play) &&
                (play.dataset.aPlayerState === 'paused' || /^play\b/i.test(play.ariaLabel || play.getAttribute('aria-label') || ''))) {
                self.__wr2ProbedPlay = true;
                play.click();
            }
        }
        if (__MUTE__ && primary && expectedDocument && !blocked && element.muted &&
            element.paused && !element.ended && !element.seeking && element.readyState >= 2 &&
            (element.__wr2Attempts || 0) < 3 && performance.now() - (element.__wr2Last ?? -Infinity) >= 2500) {
            element.__wr2Attempts = (element.__wr2Attempts || 0) + 1;
            element.__wr2Last = performance.now();
            Promise.resolve(element.play()).catch(() => {});
        }
        const currentTime = element.currentTime;
        const duration = element.duration;
        const error = element.error;
        const quality = typeof element.getVideoPlaybackQuality === 'function'
            ? element.getVideoPlaybackQuality() : null;
        video = {
            __proto__: null,
            width: element.videoWidth, height: element.videoHeight,
            currentTime: Number.isFinite(currentTime) ? currentTime : null,
            duration: Number.isFinite(duration) ? duration : null,
            readyState: element.readyState, networkState: element.networkState,
            paused: element.paused, ended: element.ended, muted: element.muted,
            errorCode: error ? error.code : null,
            totalVideoFrames: quality?.totalVideoFrames ?? null,
            droppedVideoFrames: quality?.droppedVideoFrames ?? null,
            blobSource: element.currentSrc.startsWith('blob:' + location.origin + '/'),
            bufferedCount: element.buffered.length,
            bufferedStart: element.buffered.length ? element.buffered.start(0) : null,
            bufferedEnd: element.buffered.length ? element.buffered.end(element.buffered.length - 1) : null,
            unbounded: duration === Infinity,
            seeking: element.seeking,
        };
    }
    return JSON.stringify({ __proto__: null, mse, mseMp4, mseWebm, videoCount, video,
        expectedDocument, primary, blocked, blockedReason, issues: Number(self.__wr2ProbeIssues) >>> 0 });
})()
