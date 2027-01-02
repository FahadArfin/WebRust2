(() => {
    const key = Symbol.for('webrust2.xAutoplay');
    if (window !== window.top || location.protocol !== 'https:' || location.port ||
        !/^(www\.)?(x\.com|twitter\.com)$/.test(location.hostname) ||
        document[key] || typeof IntersectionObserver !== 'function') return;

    const article = 'article, [role="article"], [data-testid="tweet"], [data-testid="cellInnerDiv"]';
    const player = '[data-testid="videoPlayer"], [data-testid="videoComponent"]';
    const control = `video, ${player}, [data-testid="playButton"]`;
    const dialog = '[role="dialog"], [aria-modal="true"]';
    const videos = new Set();
    const states = new WeakMap();
    const gestures = new WeakMap();
    const excluded = /^(about|account|compose|download|hashtag|help|i|intent|login|logout|messages|notifications|privacy|settings|share|signup|tos)$/i;
    let active = null, pending = null, timer, deadline = 0;
    let visible = true, lastScroll = -Infinity, nextColdStart = -Infinity;
    let pathname;

    function timeline() {
        const path = location.pathname.replace(/\/$/, '');
        return /^\/(home|explore|search|i\/bookmarks|i\/(lists|communities)\/\d+)$/.test(path) ||
            (/^\/[\w]{1,15}(\/(with_replies|media|likes|highlights|articles))?$/.test(path) &&
                !excluded.test(path.split('/')[1]));
    }

    function scope(video) {
        if (!video.isConnected || video.closest(dialog)) return null;
        return video.closest(article) ||
            (video.closest('main, [role="main"]') && video.closest(player));
    }

    function source(video) {
        return video.getAttribute('src') || video.currentSrc || video.querySelector('source')?.src || '';
    }

    function externalPlayback(video) {
        return video.srcObject || video.mediaKeys || video.remote?.state === 'connected' ||
            document.pictureInPictureElement === video || document.fullscreenElement?.contains(video);
    }

    function pausePreview() {
        const video = active;
        active = null;
        if (!video) return;
        const state = states.get(video);
        if (!externalPlayback(video) && !video.paused) video.pause();
        // Restore the previous mute setting once playback has stopped. A user
        // gesture or a site volume change transfers the current setting to the player.
        if (state?.restoreMute && video.paused && video.muted) video.muted = false;
        if (state) state.restoreMute = false;
    }

    function restoreHints(video, state) {
        if (video.getAttribute('preload') === 'none' && state.preload !== undefined) {
            if (state.preload === null) video.removeAttribute('preload');
            else video.setAttribute('preload', state.preload);
        }
        if (!video.autoplay && state.autoplay) video.autoplay = true;
        state.preload = undefined;
        state.autoplay = false;
    }

    function limitPreload(video, state) {
        if (state.manual || externalPlayback(video)) return;
        if (video.getAttribute('preload') !== 'none') {
            state.preload = video.getAttribute('preload');
            video.preload = 'none';
        }
        if (video.autoplay) {
            state.autoplay = true;
            video.autoplay = false;
        }
    }

    function untrack(video, state) {
        if (active === video) pausePreview();
        visibility.unobserve(video);
        videos.delete(video);
        state.ratio = 0;
        state.observed = false;
        restoreHints(video, state);
    }

    function refreshRoute() {
        if (pathname === location.pathname) return;
        pathname = location.pathname;
        if (!timeline()) {
            for (const video of videos) untrack(video, states.get(video));
            return;
        }
        scan(document);
    }

    function track(video) {
        const owner = scope(video);
        if (!owner) return;
        let state = states.get(video);
        const media = source(video);
        if (!state || (state.source && media && state.source !== media)) {
            if (state?.observed) untrack(video, state);
            state = {source: media, ratio: 0, observed: false, manual: false, blocked: false};
            states.set(video, state);
        } else if (media) {
            state.source = media;
        }
        if (!state.observed) {
            if (videos.size >= 96) return;
            // X can mount the media element after a click on its play overlay.
            const expires = gestures.get(video.closest(player) || owner) || gestures.get(owner);
            if (expires > performance.now() || (!video.paused && !video.muted)) state.manual = true;
            visibility.observe(video);
            videos.add(video);
            state.observed = true;
        }
        limitPreload(video, state);
        return state;
    }

    function scan(root) {
        if (root.localName === 'video') track(root);
        if (root.childElementCount) {
            for (const video of root.querySelectorAll('video')) {
                track(video);
                if (videos.size >= 96) break;
            }
        }
    }

    function canPreview(video, state) {
        return state.ratio >= (active === video ? 0.35 : 0.6) && video.isConnected &&
            !state.manual && !state.blocked && !video.ended && !video.seeking && !video.error &&
            !externalPlayback(video) && !!source(video);
    }

    function candidate() {
        if (!timeline() || !visible || document.hidden || document.fullscreenElement ||
            document.pictureInPictureElement || document.querySelector(dialog)) return null;
        let best = null, score = 0;
        for (const video of videos) {
            const state = states.get(video);
            if (video !== active && state.manual && !video.paused) return null;
            if (!canPreview(video, state)) continue;
            const priority = state.ratio + (video === active ? 0.15 : 0);
            if (priority > score) {
                score = priority;
                best = video;
            }
        }
        return best;
    }

    function schedule(video) {
        const now = performance.now();
        const cold = video.readyState < 2;
        deadline = cold ? Math.max(now + 160, lastScroll + 360, nextColdStart) : now + 160;
        if (timer === undefined) timer = setTimeout(startPreview, Math.ceil(deadline - now));
    }

    function choose() {
        const best = candidate();
        if (active && active !== best) pausePreview();
        if (best === pending) return;
        pending = best === active ? null : best;
        clearTimeout(timer);
        timer = undefined;
        if (pending) schedule(pending);
    }

    function startPreview() {
        timer = undefined;
        const video = pending;
        if (!video) return;
        const remaining = deadline - performance.now();
        if (remaining > 0) {
            timer = setTimeout(startPreview, Math.ceil(remaining));
            return;
        }
        pending = null;
        if (candidate() !== video) return;
        if (video.readyState < 2) nextColdStart = performance.now() + 850;
        const state = states.get(video);
        active = video;
        state.restoreMute = !video.muted;
        video.muted = true;
        const playback = video.play();
        state.playback = playback;
        playback.catch(() => {
            if (active !== video || state.playback !== playback) return;
            state.blocked = true;
            pausePreview();
            choose();
        });
    }

    const visibility = new IntersectionObserver(entries => {
        for (const entry of entries) {
            const video = entry.target;
            const state = states.get(video);
            if (!state?.observed) continue;
            const wasVisible = state.ratio > 0;
            state.ratio = entry.isIntersecting && entry.boundingClientRect.width &&
                entry.boundingClientRect.height ? entry.intersectionRatio : 0;
            if (!state.ratio) {
                state.blocked = false;
                if (wasVisible && state.manual && !video.paused && !externalPlayback(video)) video.pause();
            }
        }
        choose();
    }, {threshold: [0, 0.01, 0.35, 0.6, 0.8, 1]});

    function manual(video, state) {
        state.manual = true;
        state.restoreMute = false;
        if (active === video) active = null;
        restoreHints(video, state);
    }

    function onGesture(event) {
        if (!event.isTrusted || event.button > 0 || (event.type === 'keydown' &&
            (event.repeat || ![' ', 'Enter', 'ArrowLeft', 'ArrowRight'].includes(event.key)))) return;
        const element = event.target instanceof Element && event.target.closest(control);
        const owner = element && scope(element);
        if (!owner || !timeline()) return;
        const container = element.closest(player) || owner;
        const clips = element.localName === 'video' ? [element] : container.querySelectorAll('video');
        if (!clips.length) gestures.set(container, performance.now() + 3000);
        if (clips.length !== 1) return;
        const video = clips[0];
        const state = track(video);
        if (state) manual(video, state);
        choose();
    }

    function onMedia(event) {
        const video = event.target;
        if (video?.localName !== 'video' || !timeline()) return;
        const state = track(video);
        if (!state) return;
        if (event.type === 'play' && active !== video && !state.manual && !externalPlayback(video)) {
            // Site-initiated silent playback must follow the same viewport budget.
            if (video.muted && !video.paused) video.pause();
            else if (!video.paused) manual(video, state);
        }
        if (active === video) {
            if ((event.type === 'volumechange' && !video.muted) || event.type === 'seeking') {
                manual(video, state);
            } else if ((event.type === 'pause' && video.paused) || event.type === 'ended') {
                state.blocked = true;
                pausePreview();
            }
        }
        choose();
    }

    new MutationObserver(records => {
        const changedRoute = pathname !== location.pathname;
        refreshRoute();
        if (changedRoute) choose();
        if (!timeline()) return;
        let removed = false;
        for (const record of records) removed ||= record.removedNodes.length > 0;
        if (removed) {
            for (const video of videos) {
                if (!scope(video)) untrack(video, states.get(video));
            }
        }
        for (const record of records) {
            for (const node of record.addedNodes) {
                if (node.nodeType === Node.ELEMENT_NODE && node.isConnected) scan(node);
            }
        }
        if (removed) choose();
    }).observe(document, {childList: true, subtree: true});

    for (const event of ['pointerdown', 'mousedown', 'click', 'keydown']) {
        document.addEventListener(event, onGesture, true);
    }
    for (const event of ['loadstart', 'loadedmetadata', 'play', 'pause', 'ended', 'seeking', 'seeked',
        'volumechange', 'enterpictureinpicture', 'leavepictureinpicture']) {
        document.addEventListener(event, onMedia, true);
    }
    document.addEventListener('scroll', () => {
        lastScroll = performance.now();
        if (pending) schedule(pending);
    }, {capture: true, passive: true});
    document.addEventListener('visibilitychange', choose);
    document.addEventListener('fullscreenchange', choose);
    window.addEventListener('popstate', () => { refreshRoute(); choose(); });
    Object.defineProperty(document, key, {value: {
        setVisible(value) {
            visible = Boolean(value);
            choose();
        },
    }});
    refreshRoute();
})()
