#!/usr/bin/env python3
"""A recorded page as an ordinary local site, for an app that cannot be given a replay proxy.

server.py answers through a proxy setting that only test builds read. A finished app has none, so this server
gives the same recording a home on 127.0.0.1 instead: the page's own host is the root, every other host of the
recording is /_h/<host>/, and the addresses in pages, styles, scripts and data are rewritten to match. What the
recording does not hold is answered 404 and written to the miss log; it is never fetched.

A policy header lets the page load from this server only, for a browser that keeps such a policy. An address a
script puts together from pieces is not rewritten, so before a recording is used here, load it once in Chrome
with its network log on and see that nothing left the machine (tools/real_window/agree.py does that).

    local_copy.py page.har [--port 0] [--miss-log FILE]      prints the address of the page
"""

from __future__ import annotations

import argparse
import base64
import json
import re
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

sys.path.insert(0, str(Path(__file__).resolve().parent))
from server import HarArchive  # noqa: E402

AWAY = "/_h/"
TEXT = ("text/", "javascript", "json", "xml", "svg")
KEPT = ("content-type", "content-language", "location")     # no cookies, no policies, no caching: the same page every time
POLICY = "default-src 'self' data: blob: 'unsafe-inline' 'unsafe-eval'"
_ADDRESS = re.compile(r"(?:https?:)?(//|\\/\\/)([a-z0-9.-]+\.[a-z]{2,})(?::\d+)?(?=[/\\\"'?#)\s&]|$)", re.I)
_ROOT_URL = re.compile(r"(url\(\s*[\"']?)/(?!/|_h/)")
_INTEGRITY = re.compile(r"\sintegrity=(\"[^\"]*\"|'[^']*')", re.I)


def page_url(har: dict) -> str:
    """The recording's page: its first document answered 200."""
    for e in har["log"]["entries"]:
        r = e["response"]
        if r["status"] == 200 and "html" in ((r.get("content") or {}).get("mimeType") or ""):
            return e["request"]["url"]
    raise ValueError("the recording holds no page")


class Site:
    def __init__(self, har: dict):
        self.archive = HarArchive(har)
        self.page = urlsplit(page_url(har))
        self.home = self.page.netloc.lower()
        self.hosts = {urlsplit(e["request"]["url"]).netloc.lower() for e in har["log"]["entries"]}

    @property
    def path(self) -> str:
        return self.page.path + ("?" + self.page.query if self.page.query else "")

    def recorded_url(self, path: str) -> str:
        """The address in the recording that a path on this server stands for."""
        if path.startswith(AWAY):
            host, _, rest = path[len(AWAY):].partition("/")
            return "https://%s/%s" % (host, rest)
        return "%s://%s%s" % (self.page.scheme, self.home, path)

    def rewrite(self, text: str, host: str, css: bool = False) -> str:
        """Every address of a recorded host, plain or escaped as in JSON, becomes one on this server."""
        def here(m):
            slashes, name = m.group(1), m.group(2).lower()
            if name not in self.hosts:
                return m.group(0)       # a link elsewhere, or a name such as www.w3.org
            to = "" if name == self.home else AWAY + name
            if not m.string.startswith(("/", "\\/"), m.end()):
                to += "/"       # the host alone, without a path
            return to.replace("/", "\\/") if "\\" in slashes else to
        if css and host != self.home:       # "/x" in another host's style sheet means that host
            text = _ROOT_URL.sub(lambda m: m.group(1) + AWAY + host + "/", text)
        return _ADDRESS.sub(here, text)

    def answer(self, method: str, path: str) -> tuple[int, list, bytes] | None:
        """(status, headers, body) for a request here; None when the recording does not hold it."""
        url = self.recorded_url(path)
        entry, _ = self.archive.take(method, url)
        if entry is None:
            return None
        r = entry["response"]
        c = r.get("content") or {}
        raw = c.get("text") or ""
        body = base64.b64decode(raw) if (c.get("encoding") or "").lower() == "base64" else raw.encode("utf-8")
        headers = {h["name"].lower(): h["value"] for h in r.get("headers") or [] if h["name"].lower() in KEPT}
        kind = headers.setdefault("content-type", c.get("mimeType") or "application/octet-stream").lower()
        host = urlsplit(url).netloc.lower()
        if any(t in kind for t in TEXT):
            text = self.rewrite(body.decode("utf-8", "replace"), host, css="css" in kind)
            if "html" in kind:
                text = _INTEGRITY.sub("", text)     # the rewritten file no longer has the recorded sum
            body = text.encode("utf-8")
        if "location" in headers:
            headers["location"] = self.rewrite(headers["location"], host)
        return r["status"], sorted(headers.items()), body


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def _serve(self):
        self.rfile.read(int(self.headers.get("Content-Length") or 0))
        got = self.server.site.answer("GET" if self.command == "HEAD" else self.command, self.path)
        if got is None:
            self.server.miss("MISS %s %s" % (self.command, self.server.site.recorded_url(self.path)))
            got = 404, [("content-type", "text/plain")], b"not in the recording\n"
        status, headers, body = got
        self.send_response(status)
        for k, v in headers:
            self.send_header(k, v)
        for k, v in (("Content-Security-Policy", POLICY), ("Cache-Control", "no-store"), ("Content-Length", str(len(body)))):
            self.send_header(k, v)
        self.end_headers()
        if self.command != "HEAD":
            try:
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError):
                pass

    do_GET = do_HEAD = do_POST = do_PUT = do_DELETE = do_OPTIONS = _serve


class Server(ThreadingHTTPServer):
    daemon_threads = True
    request_queue_size = 256        # a page asks for dozens of files at once

    def __init__(self, har: dict, port: int = 0, miss_log: Path | None = None):
        super().__init__(("127.0.0.1", port), Handler)
        self.site, self.miss_log, self.lock = Site(har), miss_log, threading.Lock()

    def miss(self, line: str) -> None:
        if self.miss_log:
            with self.lock, open(self.miss_log, "a", encoding="utf-8") as f:
                f.write(line + "\n")

    @property
    def url(self) -> str:
        return "http://127.0.0.1:%d%s" % (self.server_address[1], self.site.path)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("har")
    ap.add_argument("--port", type=int, default=0)
    ap.add_argument("--miss-log", type=Path)
    a = ap.parse_args()
    s = Server(json.loads(Path(a.har).read_text(encoding="utf-8")), a.port, a.miss_log)
    print(s.url, flush=True)
    s.serve_forever()
    return 0


if __name__ == "__main__":
    sys.exit(main())
