"""Does a page hear the keyboard before anyone clicks it? keys.py --app <Chrome | hiwave binary> --out DIR

A tall page of ours, reached in several ways and not clicked. Real Space, Down and j; the page reports each keydown and
where it is scrolled to. Then a real click and the same keys again: the control, which has to work in every row.
"""
from __future__ import annotations

import argparse
import http.server
import json
import pathlib
import sys
import threading
import time
import urllib.parse

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import agree  # noqa: E402
import driver  # noqa: E402

KEYS = (("Space", 49), ("Down", 125), ("j", 38))
ROWS = {"start": "the page the browser starts with", "typed": "Cmd+L, an address, Return",
        "typed_mouse": "a click in the address bar, an address, Return", "new_tab": "Cmd+T, an address, Return",
        "link": "a real click on a link of the page before", "reload": "the Reload button", "back": "the Back button",
        "forward": "the Forward button", "reload_key": "Cmd+R", "back_key": "Cmd+["}


class Keys(agree.Agree):
    def __init__(self, args):
        super().__init__(args)
        self.log, srv = [], self

        class H(http.server.BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def do_GET(self):
                u = urllib.parse.urlparse(self.path)
                name = u.path.strip("/").removesuffix(".html")
                if name not in agree.PAGES:
                    srv.log.append((time.time(), name, dict(urllib.parse.parse_qsl(u.query))))
                    body = b"ok"
                else:
                    link = "<a href='/bravo.html' style='position:absolute;left:0;top:0;width:70%;height:100%'></a>" if name == "alpha" else ""
                    body = ("<!doctype html><title>-</title><style>html,body{margin:0;background:rgb(%d,%d,%d)}</style>"
                            "<div style='height:9000px'></div>%s<script>addEventListener('keydown',function(e){fetch('/down?p=%s&k='+"
                            "encodeURIComponent(e.key))});setInterval(function(){if(scrollY!==window.y){y=scrollY;fetch('/at?p=%s&y='+y)}},100)"
                            "</script>" % (*agree.PAGES[name], link, name, name)).encode()
                self.send_response(200)
                self.send_header("Content-Type", "text/html" if name in agree.PAGES else "text/plain")
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Cache-Control", "no-store")
                self.end_headers()
                self.wfile.write(body)

        httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
        httpd.daemon_threads = True
        threading.Thread(target=httpd.serve_forever, daemon=True).start()
        self.base = "http://127.0.0.1:%d/" % httpd.server_address[1]

    def press(self, page):
        out = {}
        for name, code in KEYS:
            t0, before = time.time(), self.y(page)
            self.hw("key", self.app.proc.pid, code)
            time.sleep(0.9)
            out[name] = {"heard": any(w == "down" and q.get("p") == page and t >= t0 for t, w, q in self.log),
                         "scrolled": self.y(page) - before}
        return out

    def y(self, page):
        got = [float(q["y"]) for _, w, q in self.log if w == "at" and q.get("p") == page]
        return round(got[-1]) if got else 0

    def row(self, row):
        self.log.clear()
        A, B = self.base + "alpha.html", self.base + "bravo.html"
        page = "alpha" if row in ("start", "back", "back_key") or row.startswith("reload") else "bravo"
        chrome = {"Back": (24, 63), "Forward": (58, 63), "Reload": (92, 63)}
        button = lambda w: self.hw("click", self.app.proc.pid, *(chrome if self.is_chrome else self.BUTTONS)[w])  # noqa: E731
        if not self.open_url(row, A):
            return None
        if row in ("link", "back", "back_key", "forward"):
            self.click_page()
            self.wait_page(row, "bravo")
        if row == "forward":
            button("Back")
            self.wait_page(row, "alpha")
        {"typed": lambda: self.type_address(B), "typed_mouse": lambda: self.type_address(B, mouse=True),
         "new_tab": lambda: self.new_tab(B), "reload": lambda: button("Reload"), "back": lambda: button("Back"),
         "forward": lambda: button("Forward"), "reload_key": self.reload, "back_key": self.back}.get(row, lambda: None)()
        time.sleep(1.5)
        if not self.wait_page(row, page):
            return None
        first = self.press(page)
        self.hw("click", self.app.proc.pid, int(self.window["w"] * 0.9), int(self.window["h"] * 0.6))      # beside alpha's link
        time.sleep(0.4)
        return {"not clicked": first, "after a click": self.press(page)}


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--app", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--rows", default=",".join(ROWS))
    ap.add_argument("--hwdrive")
    a = ap.parse_args()
    k, table = Keys(a), {}
    driver.install_stop_signals()
    try:
        for row in a.rows.split(","):
            try:
                table[row] = k.row(row)
            finally:
                k.close_page()
            print("%-12s %s" % (row, "NOT SET UP" if table[row] is None else "  ||  ".join(
                "%s: %s" % (w, ", ".join("%s %s %+d" % (n, "heard" if r["heard"] else "NOT HEARD", r["scrolled"]) for n, r in got.items()))
                for w, got in table[row].items())), flush=True)
            (k.out / "keys.json").write_text(json.dumps(table, indent=1))
        return 0
    except driver.HidUnsafe as e:
        print("STOP", e, flush=True)
        return 3
    finally:
        driver.ignore_stop_signals()
        k.close_page()


if __name__ == "__main__":
    sys.exit(main())
