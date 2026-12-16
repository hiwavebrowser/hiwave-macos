#!/usr/bin/env python3
"""TRUSTWORTHY-ORIGINS probe: which loopback host names get the headers sent only to potentially
trustworthy origins (sec-ch-ua*, sec-fetch-*).

    probe.py chrome <out.json>                    pinned Chrome (PARITY_CHROME_PATH) via chrome_load.mjs
    probe.py capture <parity-capture> <out.json>  HiWave's capture binary

One server on 127.0.0.1 serves a page that loads an image. The page is loaded by several names for that
address: 127.0.0.1 (control), app.localhost and app.localhost. (both resolve to loopback in each
browser), and, for Chrome only, probe.test mapped to 127.0.0.1 by --host-resolver-rules (a name that is
NOT potentially trustworthy: the negative control). 127.0.0.2 is not probed: macOS lo0 carries only
127.0.0.1 without an alias, which needs root. Each request's headers are recorded by Host and path.
"""
import base64
import http.server
import json
import subprocess
import sys
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
KEEP = ("sec-ch-ua", "sec-ch-ua-mobile", "sec-ch-ua-platform", "sec-fetch-dest", "sec-fetch-mode",
        "sec-fetch-site", "sec-fetch-user")
PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==")
PAGE = b'<!doctype html><p>probe</p><img src="/img.png">'


def serve():
    seen = {}

    class H(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def do_GET(self):
            host = (self.headers.get("host") or "").rsplit(":", 1)[0]
            path = self.path.split("?")[0]
            got = {k: v for k, v in ((k.lower(), v) for k, v in self.headers.items()) if k in KEEP}
            seen.setdefault(host + path, sorted(got))
            body, ct = (PNG, "image/png") if path == "/img.png" else (PAGE, "text/html")
            self.send_response(200)
            self.send_header("content-type", ct)
            self.send_header("content-length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *a):
            pass

    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv, seen


def main():
    mode = sys.argv[1]
    srv, seen = serve()
    port = srv.server_address[1]
    hosts = ["127.0.0.1", "app.localhost", "app.localhost."] + (["probe.test"] if mode == "chrome" else [])
    for host in hosts:
        url = "http://%s:%d/page" % (host, port)
        if mode == "chrome":
            subprocess.run(["node", str(HERE / "chrome_load.mjs"), url], check=False, timeout=120)
        else:
            subprocess.run([sys.argv[2], "--url", url, "--timeout-ms", "15000", "--live-ms", "1000"],
                           capture_output=True, timeout=120)
        time.sleep(0.5)
    srv.shutdown()
    Path(sys.argv[-1]).write_text(json.dumps(dict(sorted(seen.items())), indent=1) + "\n")


if __name__ == "__main__":
    main()
