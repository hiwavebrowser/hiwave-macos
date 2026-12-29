#!/usr/bin/env python3
"""REQUEST-DEST-HEADERS probe: the request headers a browser sends per fetch destination.

    probe.py chrome <out.json>                    pinned Chrome (PARITY_CHROME_PATH) via chrome_load.mjs
    probe.py capture <parity-capture> <out.json>  HiWave's capture binary

A loopback server (http://127.0.0.1: a potentially trustworthy origin, so Sec-Fetch-* are sent; `localhost` on
the same port is a different site) serves one page that loads a stylesheet, classic / crossorigin / module
scripts, an image, a web font, an iframe, fetch() in each mode, XHR with and without a page-set Accept, and a
cross-site script, image and fetch; and a second page whose script navigates without a user gesture. Every
request's Accept, Sec-Fetch-*, Upgrade-Insecure-Requests and Origin is recorded by path.

NAV-INITIATOR-METADATA adds three pages Chrome loads and then clicks (a trusted click, a user gesture): a link
(`/link` -> `/r/link-nav.html`), a button whose click handler sets `location` (`/click` -> `/r/click-nav.html`)
and a GET form (`/form` -> `/r/form-nav.html`). parity-capture cannot click, so `capture` skips them; the
engine's nav_initiator_metadata_tests click the same pages.
"""
import base64
import http.server
import json
import os
import subprocess
import sys
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
KEEP = ("accept", "sec-fetch-dest", "sec-fetch-mode", "sec-fetch-site", "sec-fetch-user",
        "upgrade-insecure-requests", "origin", "referer")
PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==")


def page(port):
    x = "http://localhost:%d" % port
    return ("""<!doctype html><html><head>
<link rel="stylesheet" href="/r/style.css">
<link rel="stylesheet" href="%(x)s/r/x-style.css">
<style>@font-face{font-family:P;src:url(/r/font.woff2) format("woff2")} body{font-family:P}</style>
<script src="/r/classic.js"></script>
<script src="/r/cors.js" crossorigin></script>
<script src="%(x)s/r/x-classic.js"></script>
<script type="module" src="/r/module.js"></script>
</head><body>probe text
<img src="/r/img.png"><img src="%(x)s/r/x-img.png">
<iframe src="/r/frame.html"></iframe>
<script>
fetch('/r/fetch-default');
fetch('/r/fetch-same-origin', {mode: 'same-origin'});
fetch('/r/fetch-no-cors', {mode: 'no-cors'});
fetch('/r/fetch-accept', {headers: {'Accept': 'application/json'}});
fetch('%(x)s/r/x-fetch');
var a = new XMLHttpRequest(); a.open('GET', '/r/xhr-async'); a.send();
var s = new XMLHttpRequest(); s.open('GET', '/r/xhr-sync', false); s.send();
var h = new XMLHttpRequest(); h.open('GET', '/r/xhr-accept', false); h.setRequestHeader('Accept', 'application/json'); h.send();
</script></body></html>""" % {"x": x}).encode()


NAV = b"<!doctype html><p>nav</p><script>location.href = '/r/script-nav.html';</script>"
# A script's a.click() on a rel=noreferrer link, no user gesture (#1964 R2).
SCRIPT_CLICK = (b"<!doctype html><a id=l rel=noreferrer href='/r/script-click-noref-nav.html'>x</a>"
                b"<script>document.getElementById('l').click();</script>")
# Each fills the top-left of the viewport, so a click at (50, 50) lands on it.
BLOCK = "display:block;width:400px;height:300px;margin:0"
CLICKS = {
    "/link": ('<!doctype html><body style="margin:0"><a href="/r/link-nav.html" style="%s">link</a>' % BLOCK).encode(),
    "/click": ('<!doctype html><body style="margin:0"><button style="%s" '
               'onclick="location.href=\'/r/click-nav.html\'">go</button>' % BLOCK).encode(),
    "/form": ('<!doctype html><body style="margin:0"><form action="/r/form-nav.html"><input type=hidden name=q '
              'value=1><button style="%s">go</button></form>' % BLOCK).encode(),
    # The element's referrer policy (#1964 R1): rel=noreferrer and referrerpolicy on a link, rel=noreferrer on
    # a GET and a POST form, and the page's own <meta name=referrer> under a plain link.
    "/link-noref": ('<!doctype html><body style="margin:0"><a rel=noreferrer href="/r/link-noref-nav.html" '
                    'style="%s">link</a>' % BLOCK).encode(),
    "/link-nrp": ('<!doctype html><body style="margin:0"><a referrerpolicy=no-referrer href="/r/link-nrp-nav.html" '
                  'style="%s">link</a>' % BLOCK).encode(),
    "/link-origin": ('<!doctype html><body style="margin:0"><a referrerpolicy=origin href="/r/link-origin-nav.html" '
                     'style="%s">link</a>' % BLOCK).encode(),
    "/form-noref": ('<!doctype html><body style="margin:0"><form rel=noreferrer action="/r/form-noref-nav.html">'
                    '<input type=hidden name=q value=1><button style="%s">go</button></form>' % BLOCK).encode(),
    "/form-post-noref": ('<!doctype html><body style="margin:0"><form method=post rel=noreferrer '
                         'action="/r/form-post-noref-nav.html"><input type=hidden name=q value=1>'
                         '<button style="%s">go</button></form>' % BLOCK).encode(),
    "/link-meta-nrp": ('<!doctype html><meta name=referrer content=no-referrer><body style="margin:0">'
                       '<a href="/r/link-meta-nrp-nav.html" style="%s">link</a>' % BLOCK).encode(),
}
TYPES = {".css": "text/css", ".js": "text/javascript", ".png": "image/png", ".woff2": "font/woff2",
         ".html": "text/html"}


def serve():
    seen = {}

    class H(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def do_GET(self):
            path = self.path.split("?")[0]
            host = (self.headers.get("host") or "").split(":")[0]
            key = ("x:" if host == "localhost" else "") + path
            seen.setdefault(key, {k: v for k, v in ((k.lower(), v) for k, v in self.headers.items()) if k in KEEP})
            port = self.server.server_address[1]
            if path == "/page":
                body, ct = page(port), "text/html"
            elif path == "/nav":
                body, ct = NAV, "text/html"
            elif path == "/script-click-noref":
                body, ct = SCRIPT_CLICK, "text/html"
            elif path in CLICKS:
                body, ct = CLICKS[path], "text/html"
            elif path.endswith(".png"):
                body, ct = PNG, "image/png"
            else:
                ext = os.path.splitext(path)[1]
                body, ct = (b"<p>frame</p>" if ext == ".html" else b"/* x */"), TYPES.get(ext, "text/plain")
            self.send_response(200)
            self.send_header("content-type", ct)
            self.send_header("content-length", str(len(body)))
            self.send_header("access-control-allow-origin", "*")
            self.end_headers()
            self.wfile.write(body)

        def do_POST(self):
            self.rfile.read(int(self.headers.get("content-length") or 0))
            self.do_GET()

        def log_message(self, *a):
            pass

    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv, seen


def main():
    mode = sys.argv[1]
    srv, seen = serve()
    base = "http://127.0.0.1:%d" % srv.server_address[1]
    loads = [(base + "/page", None), (base + "/nav", None), (base + "/script-click-noref", None)]
    loads += [(base + path, "50,50") for path in CLICKS]
    for url, click in loads:
        if mode == "chrome":
            subprocess.run(["node", str(HERE / "chrome_load.mjs"), url] + ([click] if click else []), check=False,
                           timeout=120)
        elif click:
            continue
        else:
            subprocess.run([sys.argv[2], "--url", url, "--timeout-ms", "15000", "--follow-script-navigation", "3",
                            "--live-ms", "2000"], capture_output=True, timeout=120)
        time.sleep(0.5)
    srv.shutdown()
    Path(sys.argv[-1]).write_text(json.dumps(dict(sorted(seen.items())), indent=1) + "\n")


if __name__ == "__main__":
    main()
