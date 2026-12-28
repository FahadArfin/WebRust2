r"""Check response buffers in the Windows MSE host with a loopback fixture.

From WebRust2, run:
  python mse/tests/response_buffers.py --exe .\mse\target\release\webrust2-mse.exe
  python mse/tests/response_buffers.py --exe .\mse\target\release\webrust2-mse.exe --stream-uncached 0
"""

import argparse
from base64 import b64encode
from collections import Counter
from contextlib import contextmanager
from gzip import compress
from hashlib import sha256
from http.server import BaseHTTPRequestHandler
import json
import math
import os
from pathlib import Path
from queue import Empty, Full, Queue
from random import Random
import re
from secrets import token_urlsafe
from tempfile import TemporaryDirectory, TemporaryFile
from threading import Thread
from time import monotonic, sleep
from unittest.mock import patch
from urllib.parse import parse_qs, urlsplit

from host_process import _launch_windows
from presentation import probe_events
from telemetry import _LoopbackServer


CHUNK = 64 * 1024
STREAM_SIZE = 6 * CHUNK + 23
COMPRESSED_SCRIPT = "compressed-script.js"
PAYLOADS = {
    "stream": (STREAM_SIZE, 11, "no-store"),
    "cache": (8 * CHUNK, 37, "public, max-age=60"),
    "oversize": (8 * CHUNK + 1, 47, "public, max-age=60"),
    "integrity": (CHUNK // 2 + 19, 71, "no-store"),
    "media": (2 * CHUNK + 17, 73, "public, max-age=60"),
    "media-range": (CHUNK + 29, 79, "public, max-age=60"),
    "media-integrity": (CHUNK + 31, 83, "public, max-age=60"),
}
MEDIA_TYPES = {
    "media": "video/mp4; codecs=avc1",
    "media-range": "Video/MP2T",
    "media-integrity": "audio/mp4",
}
MEDIA_RANGE_LENGTH = PAYLOADS["media-range"][0]
MEDIA_RANGE = f"bytes=16-{15 + MEDIA_RANGE_LENGTH}"
MEDIA_CONTENT_RANGE = f"bytes 16-{15 + MEDIA_RANGE_LENGTH}/{MEDIA_RANGE_LENGTH + 32}"
XHR_ROUTES = {
    ("GET", ""): "page",
    ("GET", "first"): "xhr-first",
    ("GET", "second"): "xhr-second",
    ("HEAD", "empty"): "xhr-head",
}
EXPECTED_REQUESTS = dict.fromkeys((*XHR_ROUTES.values(), *PAYLOADS), 1)
EXPECTED_REQUESTS["integrity"] = 2
EXPECTED_REQUESTS["growing"] = 2
EXPECTED_REQUESTS[COMPRESSED_SCRIPT] = 2
LAST_STAGE = "fetch-integrity-rejection"
STAGES = {
    "xhr-first", "xhr-second", "xhr-head", "fetch-stream", "fetch-cache-fill",
    "fetch-growth", "fetch-oversize", "fetch-cache-replay", "fetch-media",
    "fetch-media-range", "fetch-media-integrity", "fetch-integrity", "compressed-script",
    LAST_STAGE,
}
PROBE_ERRORS = {"invalid_sample", "evaluation_failed", "evaluation_timeout", "document_timeout"}


def compressed_script_fixture():
    # Keep the wire length high enough to trigger the old 5x estimate, and
    # place executable code after the compact hint so truncation cannot pass.
    noise = b64encode(Random(7203).randbytes(144 * 1024))
    source = (
        b"/*\n" + noise + b"\n" + b"x" * (8 * CHUNK)
        + b"\n*/\nglobalThis.responseBufferCompressedScript = true;\n"
    )
    encoded = compress(source, mtime=0)
    if len(encoded) <= 105 * 1024 or len(source) <= 8 * CHUNK:
        raise ValueError("Compressed script does not exceed both capacity thresholds")
    integrity = "sha256-" + b64encode(sha256(source).digest()).decode("ascii")
    return encoded, integrity


COMPRESSED_SCRIPT_CHECK = """\
  stage = 'compressed-script';
  const scriptFixture = fixtures['compressed-script.js'];
  function loadScript(integrity) {
    return new Promise(resolve => {
      const script = document.createElement('script');
      script.integrity = integrity;
      script.src = 'compressed-script.js';
      script.onload = () => resolve(true);
      script.onerror = () => resolve(false);
      document.head.append(script);
    });
  }
  check(!(await loadScript(scriptFixture.invalidIntegrity)), 'Invalid script integrity accepted');
  check(globalThis.responseBufferCompressedScript !== true, 'Rejected compressed script ran');
  check(await loadScript(scriptFixture.integrity), 'Compressed script failed to load');
  check(globalThis.responseBufferCompressedScript === true, 'Missing compressed script tail');
"""


@contextmanager
def serve_fixture(events, hits):
    manifest = {}
    bodies = {}
    for name, (length, seed, cache_control) in PAYLOADS.items():
        body = bytes((index * 29 + (index >> 8) * 13 + seed) & 255 for index in range(length))
        bodies[name] = body
        manifest[name] = {
            "length": length, "seed": seed, "cacheControl": cache_control,
            "contentType": MEDIA_TYPES.get(name, "application/octet-stream"),
        }
    manifest["media-range"].update(
        status=206, range=MEDIA_RANGE, contentRange=MEDIA_CONTENT_RANGE,
    )
    manifest["media-integrity"]["integrity"] = (
        "sha256-" + b64encode(sha256(bodies["media-integrity"]).digest()).decode("ascii")
    )
    digest = b64encode(sha256(bodies["integrity"]).digest()).decode("ascii")
    invalid_digest = b64encode(sha256(bodies["cache"]).digest()).decode("ascii")
    manifest["integrity"]["integrity"] = f"sha256-{digest}"
    manifest["integrity"]["invalidIntegrity"] = f"sha256-{invalid_digest}"
    compressed_script, script_integrity = compressed_script_fixture()
    manifest[COMPRESSED_SCRIPT] = {
        "integrity": script_integrity, "invalidIntegrity": f"sha256-{invalid_digest}",
    }
    page = Path(__file__).with_name("xhr-buffer.html").read_text(encoding="utf-8")
    script_check_anchor = "  stage = 'fetch-stream';"
    if page.count(script_check_anchor) != 1:
        raise ValueError("Compressed script check insertion point changed")
    page = page.replace(script_check_anchor, COMPRESSED_SCRIPT_CHECK + script_check_anchor)
    page = page.replace(
        "<!-- response-buffer-config -->",
        '<script type="application/json" id="response-buffer-config">'
        + json.dumps(manifest) + "</script>",
    ).encode("utf-8")
    prefix = f"/{token_urlsafe(24)}/"

    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, format, *args):
            pass

        def do_GET(self):
            self.respond()

        def do_HEAD(self):
            self.respond()

        def respond(self):
            url = urlsplit(self.path)
            query = parse_qs(url.query, max_num_fields=3)
            asset = url.path.removeprefix(prefix) if url.path.startswith(prefix) else ""
            if asset == "index.html" and self.command == "GET" and "result" in query:
                self.accept_result(query)
                return
            chunked = False
            content_encoding = None
            status = 200
            if asset == COMPRESSED_SCRIPT and self.command == "GET" and not query:
                name, body, cache = asset, compressed_script, "no-store"
                content_type, content_encoding = "text/javascript; charset=utf-8", "gzip"
            elif asset == "growing" and self.command == "GET" and not query:
                name = "growing"
                # A reload replaces a previously fresh cacheable representation.
                key = "oversize" if hits[name] else "cache"
                body = bodies[key]
                cache = PAYLOADS[key][2]
                content_type = "application/octet-stream"
                chunked = key == "oversize"
            elif asset in PAYLOADS and self.command == "GET" and not query:
                name, body = asset, bodies[asset]
                cache = PAYLOADS[asset][2]
                content_type = manifest[asset]["contentType"]
                if name == "media-range":
                    if self.headers.get("Range") != MEDIA_RANGE:
                        self.send_error(416)
                        return
                    status = 206
            elif asset == "index.html" and (name := XHR_ROUTES.get((self.command, query.get("xhr", [""])[0]))):
                body, cache, content_type = page, "no-cache", "text/html; charset=utf-8"
            else:
                self.send_error(404)
                return

            hits[name] += 1
            self.send_response(status)
            self.send_header("Content-Type", content_type)
            if content_encoding:
                self.send_header("Content-Encoding", content_encoding)
            if status == 206:
                self.send_header("Content-Range", MEDIA_CONTENT_RANGE)
            if chunked:
                self.send_header("Transfer-Encoding", "chunked")
            else:
                self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", cache)
            self.end_headers()
            if self.command == "HEAD":
                return
            for offset in range(0, len(body), CHUNK):
                if offset:
                    sleep(0.01)
                chunk = body[offset:offset + CHUNK]
                if chunked:
                    self.wfile.write(f"{len(chunk):x}\r\n".encode("ascii") + chunk + b"\r\n")
                else:
                    self.wfile.write(chunk)
            if chunked:
                self.wfile.write(b"0\r\n\r\n")

        def accept_result(self, query):
            status = query["result"][0]
            stage = query.get("stage", [""])[0]
            if status not in {"passed", "failed"} or stage not in STAGES:
                self.send_error(400)
                return
            detail = query.get("detail", [""])[0]
            event = {"status": status, "stage": stage}
            if re.fullmatch(r"[A-Za-z0-9 ()_-]{1,120}", detail):
                event["detail"] = detail
            try:
                events.put_nowait(event)
            except Full:
                pass
            # A 204 is outside the stream-only path and contributes no bytes.
            self.send_response(204)
            self.end_headers()

    with _LoopbackServer(Handler) as server:
        worker = Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05})
        worker.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}{prefix}index.html"
        finally:
            server.shutdown()
            server.disconnect_clients()
            worker.join()


def collect(process, events, probe_path, report, enabled, timeout):
    deadline = monotonic() + timeout
    offset = 0
    finished_at = None
    while (remaining := deadline - monotonic()) > 0:
        for next_offset, event in probe_events(probe_path, offset):
            after_page = finished_at is not None and offset >= finished_at
            offset = next_offset
            if event.get("event") == "start":
                configured = event.get("streamUncached")
                report["streamUncached"] = configured if type(configured) is bool else None
                report["compactCache"] = event.get("compactCache")
                report["compactMediaCache"] = event.get("compactMediaCache")
                if (configured is not enabled or event.get("muted") is not True
                        or report["compactCache"] is not report["expectedCompactCache"]
                        or report["compactMediaCache"] is not report["expectedCompactMediaCache"]):
                    return "probe-start-mismatch"
            elif event.get("event") == "sample":
                counters = event.get("networkBuffers")
                expected = report["expectedNetworkBuffers"]
                if not isinstance(counters, dict) or any(
                    type(counters.get(key)) is not int or counters[key] < 0 for key in expected
                ):
                    return "missing-network-counters"
                report["networkBuffers"] = {key: counters[key] for key in expected}
                if after_page:
                    if "streamUncached" not in report:
                        return "missing-probe-start"
                    return "pass" if report["networkBuffers"] == expected else "stream-counter-mismatch"
            elif event.get("event") == "error" and event.get("code") in PROBE_ERRORS:
                report["probeError"] = event["code"]

        if (code := process.poll()) is not None:
            report["exitCode"] = code
            return "host-exited"
        interval = min(0.05, remaining)
        if finished_at is not None:
            sleep(interval)
            continue
        try:
            report["page"] = events.get(timeout=interval)
        except Empty:
            continue
        if report["page"]["status"] != "passed":
            return "page-failed"
        if report["page"]["stage"] != LAST_STAGE:
            return "incomplete-page-checks"
        # Only accept a sample written after all of the page's awaits finished.
        finished_at = probe_path.stat().st_size if probe_path.exists() else 0

    if "streamUncached" not in report:
        return "missing-probe-start"
    return "missing-final-probe-sample" if finished_at is not None else "missing-page-result"


def run(args, report):
    events = Queue(maxsize=1)
    hits = Counter()
    enabled = args.stream_uncached == "1"
    with TemporaryDirectory(prefix="webrust2-response-buffers-") as directory, TemporaryFile() as log:
        probe_path = Path(directory).resolve() / "probe.jsonl"
        with serve_fixture(events, hits) as url:
            command = [str(args.exe.resolve()), "--probe", "--muted", "--report", str(probe_path), url]
            with patch.dict(os.environ, WEBRUST2_STREAM_UNCACHED=args.stream_uncached,
                            WEBRUST2_COMPACT_CACHE=args.compact_cache,
                            WEBRUST2_COMPACT_MEDIA_CACHE=args.compact_media_cache):
                with _launch_windows(command, log, True) as process:
                    status = collect(process, events, probe_path, report, enabled, args.timeout)
    report["requests"] = dict(hits)
    if status == "pass" and hits != report["expectedRequests"]:
        return "origin-request-count-mismatch"
    return status


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--exe", required=True, type=Path, help="WebRust2 MSE host executable")
    parser.add_argument("--compact-cache", choices=("0", "1"), default="1",
                        help="Compare bounded retention with ordinary cache admission")
    parser.add_argument("--compact-media-cache", choices=("0", "1"), default="1",
                        help="Compare skipping eligible media replays with normal compact admission")
    parser.add_argument("--stream-uncached", choices=("0", "1"), default="1",
                        help="Enable uncached streaming (default) or run the buffered control")
    parser.add_argument("--timeout", type=float, default=10, help="Host timeout in seconds")
    args = parser.parse_args()
    if not math.isfinite(args.timeout) or args.timeout <= 0:
        parser.error("--timeout must be finite and positive")
    if os.name != "nt" or not args.exe.is_file():
        parser.error("--exe must point to a built Windows MSE host")

    skip_media_replay = args.compact_media_cache == args.compact_cache == args.stream_uncached == "1"
    report = {
        "expectedNetworkBuffers": {
            "streamedResponses": int(args.stream_uncached),
            "streamedBytes": STREAM_SIZE if args.stream_uncached == "1" else 0,
            "discardedOversizedReplays": 4 if args.compact_cache == args.stream_uncached == "1" else 0,
            "skippedMediaReplays": 4 if skip_media_replay else 0,
            "skippedMediaReplayBytes": (
                2 * (PAYLOADS["media"][0] + MEDIA_RANGE_LENGTH) if skip_media_replay else 0
            ),
        },
        "expectedRequests": {
            **EXPECTED_REQUESTS,
            "oversize": 1 + int(args.compact_cache),
            "growing": 2 + int(args.compact_cache),
            "media": 1 + int(skip_media_replay),
            "media-range": 1 + int(skip_media_replay),
        },
        "expectedCompactCache": args.compact_cache == "1",
        "expectedCompactMediaCache": skip_media_replay,
    }
    start = monotonic()
    try:
        report["status"] = run(args, report)
    except OSError as error:
        report.update(status="harness-error", osError=getattr(error, "winerror", error.errno))
    except (RuntimeError, ValueError):
        report.update(status="harness-error", detail="The host probe report could not be read")
    report["elapsedSeconds"] = round(monotonic() - start, 3)
    print(json.dumps(report, indent=2))
    if report["status"] == "harness-error":
        return 2
    return 0 if report["status"] == "pass" else 1


if __name__ == "__main__":
    raise SystemExit(main())
