"""Generate small synthetic media segments for the MSE integration tests."""

import subprocess
from collections.abc import Iterator
from pathlib import Path
from tempfile import TemporaryDirectory
from typing import NamedTuple, TypedDict


class Fixture(TypedDict):
    mime: str
    init: str
    segments: list[str]


class _Box(NamedTuple):
    kind: bytes
    start: int
    payload: int
    end: int


_VIDEO = "testsrc2=size=160x90:rate=12"
_AUDIO = "sine=frequency=440:sample_rate=48000"
_AVC = (
    "-c:v", "libx264", "-preset", "ultrafast", "-profile:v", "baseline",
    "-level:v", "3.0", "-pix_fmt", "yuv420p", "-threads:v", "1",
    "-g", "12", "-keyint_min", "12", "-sc_threshold", "0", "-bf", "0",
)
_AAC = ("-c:a", "aac", "-profile:a", "aac_low", "-b:a", "64k")
WEBM_CODECS = {
    "webm": ("libvpx", "vp8"),
    "vp9": ("libvpx-vp9", "vp09.00.10.08"),
}


def _encode(ffmpeg: str, args: list[str], output: Path) -> None:
    try:
        subprocess.run(
            [
                ffmpeg, "-hide_banner", "-loglevel", "error", "-nostdin",
                "-filter_threads", "1", "-y", *args, str(output),
            ],
            check=True,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=10,
        )
    except subprocess.CalledProcessError as error:
        raise RuntimeError(
            f"FFmpeg could not generate {output.name}: {error.stderr.strip()}"
        ) from error
    except subprocess.TimeoutExpired as error:
        raise RuntimeError(f"FFmpeg timed out generating {output.name}") from error


def _boxes(data: bytes, start: int, end: int) -> Iterator[_Box]:
    while start < end:
        if end - start < 8:
            raise ValueError("Truncated MP4 box header")
        size = int.from_bytes(data[start:start + 4], "big")
        kind = data[start + 4:start + 8]
        header_size = 8
        if size == 1:
            if end - start < 16:
                raise ValueError("Truncated MP4 extended box header")
            size = int.from_bytes(data[start + 8:start + 16], "big")
            header_size = 16
        elif size == 0:
            size = end - start
        if size < header_size or start + size > end:
            raise ValueError(f"Invalid size for MP4 box {kind!r}")
        yield _Box(kind, start, start + header_size, start + size)
        start += size


def _avc_codec(data: bytes, movie: _Box) -> str:
    boxes = [movie]
    for kind, skip in (
        (b"trak", 0), (b"mdia", 0), (b"minf", 0), (b"stbl", 0),
        (b"stsd", 0), (b"avc1", 8), (b"avcC", 78),
    ):
        boxes = [
            child
            for box in boxes
            for child in _boxes(data, box.payload + skip, box.end)
            if child.kind == kind
        ]
    if len(boxes) != 1:
        raise ValueError("Expected one AVC decoder configuration in the MP4 fixture")
    config = boxes[0]
    if config.end - config.payload < 4 or data[config.payload] != 1:
        raise ValueError("Invalid AVC decoder configuration")
    profile = data[config.payload + 1:config.payload + 4].hex().upper()
    return f"avc1.{profile}"


def _write_segments(
    directory: Path,
    name: str,
    container_extension: str,
    media_extension: str,
    mime: str,
    data: bytes,
    fragments: list[tuple[int, int]],
) -> Fixture:
    if len(fragments) < 2:
        raise ValueError(f"Expected multiple media segments for the {name} fixture")
    init = f"{name}-init.{container_extension}"
    (directory / init).write_bytes(data[:fragments[0][0]])
    segments = []
    for index, (start, end) in enumerate(fragments, 1):
        segment = f"{name}-{index:02}.{media_extension}"
        (directory / segment).write_bytes(data[start:end])
        segments.append(segment)
    return {"mime": mime, "init": init, "segments": segments}


def _mp4(directory: Path, name: str, data: bytes) -> Fixture:
    boxes = list(_boxes(data, 0, len(data)))
    starts = [index for index, box in enumerate(boxes) if box.kind == b"moof"]
    if not starts:
        raise ValueError("The MP4 fixture has no movie fragments")
    initialization = {box.kind: box for box in boxes[:starts[0]]}
    if b"ftyp" not in initialization or b"moov" not in initialization:
        raise ValueError("The MP4 fixture has incomplete initialization")

    fragments = []
    for start, stop in zip(starts, starts[1:] + [len(boxes)], strict=True):
        media = boxes[start + 1:stop]
        if not media or any(box.kind != b"mdat" for box in media):
            raise ValueError("Expected a complete moof and mdat sequence")
        fragments.append((boxes[start].start, media[-1].end))

    codecs = []
    if name != "audio":
        codecs.append(_avc_codec(data, initialization[b"moov"]))
    if name != "video":
        codecs.append("mp4a.40.2")
    content_type = "audio/mp4" if name == "audio" else "video/mp4"
    mime = f'{content_type}; codecs="{", ".join(codecs)}"'
    return _write_segments(directory, name, "mp4", "m4s", mime, data, fragments)


def _ebml_vint(data: bytes, offset: int, end: int, *, size: bool) -> tuple[int, int]:
    if offset >= end or data[offset] == 0:
        raise ValueError("Invalid WebM element header")
    width = 9 - data[offset].bit_length()
    if offset + width > end:
        raise ValueError("Truncated WebM element header")
    value = int.from_bytes(data[offset:offset + width], "big")
    if size:
        mask = (1 << (7 * width)) - 1
        value &= mask
        if value == mask:
            value = -1
    return value, offset + width


def _ebml_elements(
    data: bytes, start: int, end: int, *, allow_unknown_segment: bool = False,
) -> Iterator[tuple[int, int, int, int]]:
    while start < end:
        element_id, size_offset = _ebml_vint(data, start, end, size=False)
        size, payload = _ebml_vint(data, size_offset, end, size=True)
        if size == -1:
            if not allow_unknown_segment or element_id != 0x18538067:
                raise ValueError("Unexpected unknown WebM element size")
            size = end - payload
        element_end = payload + size
        if element_end > end:
            raise ValueError("Truncated WebM element payload")
        yield element_id, start, payload, element_end
        start = element_end


def _webm(directory: Path, name: str, codec: str, data: bytes) -> Fixture:
    top_level = list(_ebml_elements(data, 0, len(data), allow_unknown_segment=True))
    if [element[0] for element in top_level] != [0x1A45DFA3, 0x18538067]:
        raise ValueError("Expected a WebM header and Segment")
    _, _, payload, end = top_level[1]
    initialization = set()
    fragments = []
    for element_id, start, _, element_end in _ebml_elements(data, payload, end):
        if element_id == 0x1F43B675:
            fragments.append((start, element_end))
        elif not fragments:
            initialization.add(element_id)
    if not {0x1549A966, 0x1654AE6B}.issubset(initialization):
        raise ValueError("The WebM fixture has incomplete initialization")
    return _write_segments(
        directory, name, "webm", "webm", f'video/webm; codecs="{codec}, opus"',
        data, fragments,
    )


def generate(
    directory: Path, ffmpeg: str, *, tracks: set[str], seconds: float = 3.5,
) -> dict[str, Fixture]:
    """Write initialization and media segments, returning their relative names."""
    directory.mkdir(parents=True, exist_ok=True)
    fixtures: dict[str, Fixture] = {}
    video_source = f"{_VIDEO}:duration={seconds}"
    audio_source = f"{_AUDIO}:duration={seconds}"
    with TemporaryDirectory(prefix="mse-fixtures-") as scratch:
        temporary = Path(scratch)
        for name, video, audio in (
            ("muxed", True, True), ("video", True, False), ("audio", False, True),
        ):
            if name not in tracks:
                continue
            args = []
            if video:
                args.extend(("-f", "lavfi", "-i", video_source))
            if audio:
                args.extend(("-f", "lavfi", "-i", audio_source))
            if video:
                args.extend(("-map", "0:v:0", *_AVC))
            if audio:
                args.extend(("-map", "1:a:0" if video else "0:a:0", *_AAC))
            if not video:
                args.extend(("-frag_duration", "1000000"))
            args.extend((
                "-movflags", "+empty_moov+default_base_moof+frag_keyframe+skip_trailer",
                "-f", "mp4",
            ))
            source = temporary / f"{name}.mp4"
            _encode(ffmpeg, args, source)
            fixtures[name] = _mp4(directory, name, source.read_bytes())

        for name, (encoder, codec) in WEBM_CODECS.items():
            if name not in tracks:
                continue
            source = temporary / f"{name}.webm"
            _encode(ffmpeg, [
                "-f", "lavfi", "-i", video_source, "-f", "lavfi", "-i", audio_source,
                "-map", "0:v:0", "-map", "1:a:0",
                "-c:v", encoder, "-deadline", "realtime", "-cpu-used", "8",
                "-pix_fmt", "yuv420p",
                "-b:v", "180k", "-threads:v", "1", "-g", "12", "-keyint_min", "12",
                "-c:a", "libopus", "-b:a", "48k",
                "-live", "1", "-cluster_time_limit", "1000", "-f", "webm",
            ], source)
            fixtures[name] = _webm(directory, name, codec, source.read_bytes())
    return fixtures
