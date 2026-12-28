// SPDX-License-Identifier: MPL-2.0
(() => {
    if (self !== top) {
        return JSON.stringify(null);
    }

    const mse = typeof MediaSource === "function";
    const canCheckMseTypes = mse && typeof MediaSource.isTypeSupported === "function";
    const mseMp4 = canCheckMseTypes &&
        MediaSource.isTypeSupported('video/mp4; codecs="avc1.42E01E, mp4a.40.2"');
    const mseWebm = canCheckMseTypes &&
        MediaSource.isTypeSupported('video/webm; codecs="vp9, opus"');

    const videos = document.getElementsByTagName("video");
    const videoCount = videos.length;
    if (__MUTE__) {
        const muteCount = Math.min(videoCount, 16);
        for (let index = 0; index < muteCount; index += 1) {
            videos[index].muted = true;
        }
    }

    const firstVideo = videos[0];
    let video = null;
    if (firstVideo) {
        const currentTime = firstVideo.currentTime;
        const duration = firstVideo.duration;
        const error = firstVideo.error;
        const quality = typeof firstVideo.getVideoPlaybackQuality === "function"
            ? firstVideo.getVideoPlaybackQuality()
            : null;
        video = {
            __proto__: null,
            width: firstVideo.videoWidth,
            height: firstVideo.videoHeight,
            currentTime: Number.isFinite(currentTime) ? currentTime : null,
            duration: Number.isFinite(duration) ? duration : null,
            readyState: firstVideo.readyState,
            networkState: firstVideo.networkState,
            paused: firstVideo.paused,
            ended: firstVideo.ended,
            muted: firstVideo.muted,
            errorCode: error ? error.code : null,
            totalVideoFrames: quality?.totalVideoFrames ?? null,
            droppedVideoFrames: quality?.droppedVideoFrames ?? null,
        };
    }

    return JSON.stringify({ __proto__: null, mse, mseMp4, mseWebm, videoCount, video });
})()
