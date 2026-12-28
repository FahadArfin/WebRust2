"""Verify the headless browser by measuring a page served over loopback."""

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import secrets
import subprocess
import threading
import time
from urllib.parse import parse_qs, urlsplit


PAGE = """<!doctype html>
<html lang="en">
<meta charset="utf-8">
<title>WebRust2 smoke test</title>
<style>
  #target {
    position: absolute;
    left: 19px;
    top: 11px;
    width: 123px;
    height: 37px;
    background-color: rgb(12, 34, 56);
  }
  #child { margin-left: 23px; width: 31px; height: 7px; }
</style>
<div id="target"><div id="child"></div></div>
<script>
  const target = document.getElementById("target");
  const child = document.getElementById("child");
  const box = target.getBoundingClientRect();
  const childBox = child.getBoundingClientRect();
  const style = getComputedStyle(target);
  const video = document.createElement("video");
  const media = {
    mediaSource: typeof MediaSource === "function",
    encryptedMedia: typeof navigator.requestMediaKeySystemAccess === "function",
    h264: video.canPlayType('video/mp4; codecs="avc1.42E01E"'),
    av1: video.canPlayType('video/mp4; codecs="av01.0.08M.08"'),
    vp9: video.canPlayType('video/webm; codecs="vp09.00.10.08"'),
    videoFrameCallback: typeof video.requestVideoFrameCallback === "function"
  };
  const proof = {
    media,
    left: box.left,
    top: box.top,
    width: box.width,
    height: box.height,
    childOffset: childBox.left - box.left,
    childWidth: childBox.width,
    computedWidth: style.width,
    backgroundColor: style.backgroundColor,
  };
  fetch("/beacon?token=__TOKEN__&proof=" + encodeURIComponent(JSON.stringify(proof)));
</script>
"""

EXPECTED_LAYOUT = {
    "left": 19,
    "top": 11,
    "width": 123,
    "height": 37,
    "childOffset": 23,
    "childWidth": 31,
    "computedWidth": "123px",
    "backgroundColor": "rgb(12, 34, 56)",
}


def valid_media(value):
    if not isinstance(value, dict):
        return False
    boolean = ("mediaSource", "encryptedMedia", "videoFrameCallback")
    codecs = ("h264", "av1", "vp9")
    return (
        set(value) == set(boolean + codecs)
        and all(type(value[k]) is bool for k in boolean)
        and all(value[k] in ("", "maybe", "probably") for k in codecs)
    )


def run_smoke(executable, timeout_seconds):
    token = secrets.token_urlsafe(24)
    page = PAGE.replace("__TOKEN__", token).encode("utf-8")
    beacon = threading.Event()
    received_layout = None

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, format, *args):
            pass

        def do_GET(self):
            nonlocal received_layout
            request = urlsplit(self.path)
            if request.path == "/token":
                self.send_response(200)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.send_header("Cache-Control", "no-store")
                self.send_header("Content-Length", str(len(page)))
                self.end_headers()
                self.wfile.write(page)
                return

            if request.path != "/beacon":
                self.send_error(404)
                return

            try:
                query = parse_qs(request.query, max_num_fields=2)
            except ValueError:
                self.send_error(400)
                return
            if query.get("token") != [token]:
                self.send_error(404)
                return

            try:
                received_layout = json.loads(query.get("proof", [""])[0])
            except ValueError:
                received_layout = None
            self.send_response(204)
            self.end_headers()
            beacon.set()

    try:
        server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    except OSError:
        return {"status": "failed", "error": "Could not bind the loopback server."}

    with server:
        serving = threading.Thread(
            target=server.serve_forever, kwargs={"poll_interval": 0.1}, daemon=True
        )
        serving.start()
        try:
            url = f"http://127.0.0.1:{server.server_port}/token"
            try:
                process = subprocess.Popen(
                    [str(executable), "--headless", url],
                    stdin=subprocess.DEVNULL,
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                    creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
                )
            except OSError:
                return {"status": "failed", "error": "Could not launch WebRust2."}

            try:
                deadline = time.monotonic() + timeout_seconds
                while not beacon.is_set():
                    remaining = deadline - time.monotonic()
                    if remaining <= 0:
                        return {
                            "status": "failed",
                            "error": "Timed out waiting for the JavaScript layout beacon.",
                        }
                    if beacon.wait(min(remaining, 0.1)):
                        break
                    exit_code = process.poll()
                    if exit_code is not None and not beacon.wait(min(remaining, 0.2)):
                        return {
                            "status": "failed",
                            "error": "WebRust2 exited before sending the layout beacon.",
                            "exit_code": exit_code,
                        }

                media = received_layout.pop("media", None) if isinstance(received_layout, dict) else None
                if not valid_media(media):
                    return {"status": "failed", "error": "Invalid media API measurements."}
                if received_layout != EXPECTED_LAYOUT:
                    return {
                        "status": "failed",
                        "error": "The JavaScript layout measurements did not match.",
                    }
                try:
                    code = process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    return {"status": "failed", "error": "Servo failed to exit after layout."}
                if code != 0:
                    return {"status": "failed", "error": "Servo failed during shutdown.", "exit_code": code}
                return {
                    "status": "passed",
                    "layout": received_layout,
                    "media_api": media,
                    "playback": "unverified",
                }
            finally:
                # The broker's Windows job owns the engine tree and closes with it.
                if process.poll() is None:
                    process.terminate()
                    try:
                        process.wait(timeout=3)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait(timeout=3)
        finally:
            server.shutdown()
            serving.join()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, required=True)
    parser.add_argument("--timeout-seconds", type=int, default=45)
    arguments = parser.parse_args()
    if arguments.timeout_seconds <= 0:
        parser.error("--timeout-seconds must be positive")

    start = time.monotonic()
    executable = arguments.exe.resolve()
    if executable.is_file():
        result = run_smoke(executable, arguments.timeout_seconds)
    else:
        result = {"status": "failed", "error": "WebRust2 executable was not found."}
    result["elapsed_seconds"] = round(time.monotonic() - start, 3)
    print(json.dumps(result, sort_keys=True))
    return 0 if result["status"] == "passed" else 1


if __name__ == "__main__":
    raise SystemExit(main())
