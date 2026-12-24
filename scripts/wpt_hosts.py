#!/usr/bin/env python3
"""WPT testharness pages that need WPT's own server: other hosts, https, `.sub.`, `.headers` and `.py` files.

Starts `wpt serve` from a WPT checkout on loopback ports, and a proxy that parity-capture asks for every URL
(`--wpt --replay-proxy`), so no hosts file and no certificate is needed. Prints one JSON row per page to --output,
as scripts/wpt_testharness.py does; https for a page named `.https.`. Nothing leaves the machine.

  scripts/wpt_hosts.py --root ~/wpt --host target/debug/parity-capture --output out.jsonl /content-security-policy/...
  scripts/wpt_hosts.py --root ~/wpt --serve 18090        only the servers, for another browser
"""
import argparse
import concurrent.futures
import http.client
import json
import os
import signal
import socket
import ssl
import subprocess
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

from wpt_testharness import run_page

HTTP, HTTPS, WS, WSS = [18000, 18001], [18443, 18444], 18002, 18445
TLS = ssl._create_unverified_context()  # WPT's own certificate, on loopback


def port_in_use():
    """A port of ours that something answers on: another copy's servers, whose pages would be taken for this
    checkout's. Asked by connecting, as a bind also fails on the closed connections of a run just before."""
    for port in (*HTTP, *HTTPS, WS, WSS):
        try:
            socket.create_connection(("127.0.0.1", port), timeout=2).close()
            return port
        except OSError:
            pass
    return None


def start_wpt(root):
    certs = root / "tools" / "certs"
    unused = ("http-local", "http-public", "https-local", "https-public", "h2", "webtransport-h3", "dns")
    config = {
        "check_subdomains": False,
        "server_host": "127.0.0.1",
        "browser_host": "web-platform.test",
        "alternate_hosts": {"alt": "not-web-platform.test"},
        "ports": {"http": HTTP, "https": HTTPS, "ws": [WS], "wss": [WSS], **{name: [] for name in unused}},
        "ssl": {"type": "pregenerated", "pregenerated": {
            "host_key_path": str(certs / "web-platform.test.key"),
            "host_cert_path": str(certs / "web-platform.test.pem")}},
    }
    with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False) as file:
        json.dump(config, file)
    # Its own session: `wpt serve` has a process per port, and they are ended together.
    server = subprocess.Popen([sys.executable, str(root / "wpt"), "--venv", str(root / ".no-venv"), "--skip-venv-setup",
                               "serve", "--config", file.name, "--no-h2"],
                              cwd=root, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
    return server, file.name


def stop_wpt(server, config):
    try:
        os.killpg(server.pid, signal.SIGTERM)
    except (ProcessLookupError, PermissionError):  # it ended by itself (macOS answers with the second)
        pass
    server.wait()
    os.unlink(config)
    for _ in range(50):  # its processes end a moment after it, and the next run asks for free ports
        if not port_in_use():
            break
        time.sleep(0.2)


def ask(url, method="GET", headers=(), body=None):
    """The answer of WPT's server for `url`, or None where it has none (a network error)."""
    port = url.port or {"http": 80, "https": 443}.get(url.scheme)
    if port not in HTTP + HTTPS:
        return None
    connection = (http.client.HTTPSConnection("127.0.0.1", port, context=TLS, timeout=70) if url.scheme == "https"
                  else http.client.HTTPConnection("127.0.0.1", port, timeout=70))
    try:
        path = (url.path or "/") + ("?" + url.query if url.query else "")
        connection.putrequest(method, path, skip_host=True, skip_accept_encoding=True)
        connection.putheader("Host", url.netloc)
        for name, value in headers:
            if name.lower() not in ("host", "x-original-url", "connection", "accept-encoding"):
                connection.putheader(name, value)
        connection.endheaders(body)
        response = connection.getresponse()
        return response.status, response.reason, response.getheaders(), response.read()
    except (OSError, http.client.HTTPException):
        return None
    finally:
        connection.close()


class Proxy(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    report = Path(__file__).with_name("wpt_report.js").read_bytes()

    def log_message(self, *args):
        pass

    def answer(self):
        self.close_connection = True
        url = urlsplit(self.headers.get("x-original-url") or "")
        length = int(self.headers.get("content-length") or 0)
        answer = ask(url, self.command, self.headers.items(), self.rfile.read(length) if length else None)
        if answer is None:
            return
        status, reason, headers, body = answer
        if url.path == "/resources/testharnessreport.js" and status == 200:
            body += b"\n;" + self.report
        self.send_response_only(status, reason)
        for name, value in headers:
            if name.lower() not in ("content-length", "transfer-encoding", "connection"):
                self.send_header(name, value)
        length = dict((name.lower(), value) for name, value in headers).get("content-length") if self.command == "HEAD" else None
        self.send_header("Content-Length", length or str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)

    do_GET = do_HEAD = do_POST = do_PUT = do_DELETE = do_PATCH = do_OPTIONS = answer


def url_of(page):
    secure = any(mark in page for mark in (".https.", ".h2.", ".serviceworker."))
    return f"{'https' if secure else 'http'}://web-platform.test:{(HTTPS if secure else HTTP)[0]}/{page.lstrip('/')}"


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--root", required=True, type=Path)
    parser.add_argument("--host", type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--timeout", type=int, default=15)
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--list", type=Path, help="a file of pages, one per line")
    parser.add_argument("--serve", type=int, metavar="PORT")
    parser.add_argument("pages", nargs="*")
    args = parser.parse_args()
    root = args.root.resolve(strict=True)
    pages = args.pages + (args.list.read_text(encoding="utf-8").split() if args.list else [])
    if not args.serve and not (pages and args.host and args.output):
        parser.error("--host, --output and pages, or --serve")
    port = port_in_use()
    if port:
        sys.exit(f"port {port} is in use: another copy of this script, or servers one left behind")
    for name in (signal.SIGTERM, signal.SIGHUP, signal.SIGALRM):
        signal.signal(name, lambda *_: sys.exit(1))
    server, config = start_wpt(root)
    try:
        ready = urlsplit(url_of("/resources/testharness.js"))
        for _ in range(120):
            if server.poll() is not None:
                sys.exit(f"wpt serve did not start: it ended with {server.returncode}")
            if (ask(ready) or [0])[0] == 200 and (ask(urlsplit(url_of("/resources/.https.")))):
                break
            time.sleep(0.5)
        else:
            sys.exit("wpt serve did not start")
        with ThreadingHTTPServer(("127.0.0.1", args.serve or 0), Proxy) as proxy:
            if args.serve:
                print(f"proxy on {proxy.server_port}", flush=True)
                proxy.serve_forever()
            threading.Thread(target=proxy.serve_forever, daemon=True).start()
            host = args.host.resolve(strict=True)

            def run(page):
                command = [host, "--wpt", "--url", url_of(page), "--replay-proxy", f"http://127.0.0.1:{proxy.server_port}",
                           "--timeout-ms", str(args.timeout * 1000)]
                return run_page(command, page, args.timeout + 2)

            with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool, \
                    args.output.open("w", encoding="utf-8", newline="\n") as output:
                for row in pool.map(run, pages):
                    print(json.dumps(row, ensure_ascii=False), file=output, flush=True)
            proxy.shutdown()
    finally:
        stop_wpt(server, config)


if __name__ == "__main__":
    main()
