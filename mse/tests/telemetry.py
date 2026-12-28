"""Loopback-only page, fixture, and report server for MSE integration tests."""

from collections.abc import Iterator
from contextlib import contextmanager
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from queue import Full, Queue
from urllib.parse import quote

import json
import mimetypes
import secrets
import socket
import threading


MAX_REPORT_BYTES = 64 * 1024


class _LoopbackServer(ThreadingHTTPServer):
    daemon_threads = False

    def __init__(self, handler: type[BaseHTTPRequestHandler]) -> None:
        self._clients: set[socket.socket] = set()
        self._clients_lock = threading.Lock()
        super().__init__(("127.0.0.1", 0), handler)

    def process_request(self, request: socket.socket, client_address: tuple) -> None:
        request.settimeout(5)
        with self._clients_lock:
            self._clients.add(request)
        super().process_request(request, client_address)

    def shutdown_request(self, request: socket.socket) -> None:
        with self._clients_lock:
            self._clients.discard(request)
        super().shutdown_request(request)

    def disconnect_clients(self) -> None:
        with self._clients_lock:
            for client in self._clients:
                try:
                    client.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass

    def handle_error(self, request: socket.socket, client_address: tuple) -> None:
        # Browser disconnects, including during teardown, should remain quiet.
        pass


def _reject_constant(value: str) -> None:
    raise ValueError(f"invalid JSON constant: {value}")


@contextmanager
def serve(
    page: str, media: dict[str, bytes], events: Queue[dict]
) -> Iterator[str]:
    """Serve one page and its media, and enqueue objects posted to ./report."""
    prefix = f"/{secrets.token_urlsafe(24)}/"
    page_path = f"{prefix}index.html"
    report_path = f"{prefix}report"
    assets = {page_path: ("text/html; charset=utf-8", page.encode("utf-8"))}
    for filename, body in media.items():
        if not filename or filename in {".", "..", "index.html", "report"}:
            raise ValueError(f"invalid fixture filename: {filename!r}")
        if "/" in filename or "\\" in filename:
            raise ValueError(f"invalid fixture filename: {filename!r}")
        content_type = mimetypes.guess_type(filename)[0] or "application/octet-stream"
        assets[f"{prefix}{quote(filename, safe='')}"] = (content_type, body)

    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, format: str, *args: object) -> None:
            pass

        def _status(self, status: HTTPStatus, *, close: bool = False) -> None:
            self.send_response(status)
            if close:
                self.send_header("Connection", "close")
            if status != HTTPStatus.NO_CONTENT:
                self.send_header("Content-Length", "0")
            self.end_headers()

        def _serve_asset(self, *, include_body: bool) -> None:
            if (
                "Transfer-Encoding" in self.headers
                or self.headers.get_all("Content-Length", []) not in ([], ["0"])
            ):
                self._status(HTTPStatus.BAD_REQUEST, close=True)
                return

            # Check the original target because the base handler normalizes //.
            asset = assets.get(self.requestline.split()[1])
            if asset is None:
                self._status(HTTPStatus.NOT_FOUND)
                return

            content_type, body = asset
            self.send_response(HTTPStatus.OK)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            if include_body:
                self.wfile.write(body)

        def do_GET(self) -> None:
            self._serve_asset(include_body=True)

        def do_HEAD(self) -> None:
            self._serve_asset(include_body=False)

        def do_POST(self) -> None:
            if self.requestline.split()[1] != report_path:
                self._status(HTTPStatus.NOT_FOUND, close=True)
                return

            lengths = self.headers.get_all("Content-Length", [])
            if (
                "Transfer-Encoding" in self.headers
                or len(lengths) != 1
                or not lengths[0].isascii()
                or not lengths[0].isdecimal()
            ):
                self._status(HTTPStatus.BAD_REQUEST, close=True)
                return

            length = lengths[0].lstrip("0") or "0"
            if len(length) > len(str(MAX_REPORT_BYTES)) or int(length) > MAX_REPORT_BYTES:
                self._status(HTTPStatus.REQUEST_ENTITY_TOO_LARGE, close=True)
                return

            size = int(length)
            body = self.rfile.read(size)
            if len(body) != size:
                self._status(HTTPStatus.BAD_REQUEST, close=True)
                return

            try:
                report = json.loads(body.decode("utf-8"), parse_constant=_reject_constant)
            except (ValueError, RecursionError):
                self._status(HTTPStatus.BAD_REQUEST)
                return

            if not isinstance(report, dict):
                self._status(HTTPStatus.BAD_REQUEST)
                return

            try:
                events.put_nowait(report)
            except Full:
                self._status(HTTPStatus.SERVICE_UNAVAILABLE)
                return
            self._status(HTTPStatus.NO_CONTENT)

    with _LoopbackServer(Handler) as server:
        worker = threading.Thread(
            target=server.serve_forever, kwargs={"poll_interval": 0.05}
        )
        worker.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}{page_path}"
        finally:
            server.shutdown()
            server.disconnect_clients()
            worker.join()
