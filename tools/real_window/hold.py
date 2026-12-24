"""How long a browser keeps the old page's picture after the next page has committed and cannot draw yet.

    hold.py --app <Chrome | hiwave binary> --out DIR [--rows timer,link,...] [--to same,port,site] [--runs 2]

The next page's stylesheet takes 9 s, so it has nothing to draw. Each way of getting there is a row, each to the same
origin, to another port of the host (same site) and to another site (localhost). Input is real mouse and keys. The next
page reports its own start from the first script in its head: that is Chrome's commit, to a few ms (HiWave's: `started`). The old page reports
navigator.userActivation as it leaves, so a row says whether the user had touched it. A row whose page was not left, or
which left with another activation than it is about, is "not set up".
"""
from __future__ import annotations

import argparse
import http.server
import json
import pathlib
import shutil
import subprocess
import sys
import threading
import time
import urllib.parse

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import agree  # noqa: E402
import driver  # noqa: E402

CSS_MS = 9000
# row: (what it is, (the user is just now active on the old page, the user has ever been); None: not asserted)
ROWS = {
    "timer": ("a timer sets location; the page was never touched", (False, False)),
    "timer_old_click": ("a timer sets location 6.5 s after a real click", (False, True)),
    "timer_fresh_click": ("a timer sets location within 1 s of a real click", (True, True)),
    "link": ("a real click on a link", None),
    "click_script": ("a real click whose handler sets location", (True, True)),
    "meta_refresh": ("<meta http-equiv=refresh>; the page was never touched", None),
    "redirect": ("a timer sets location to a URL the server redirects (302); never touched", (False, False)),
    # Chrome gives Cmd+L to the page first, and that alone makes the page one the user has touched.
    "typed": ("Cmd+L and an address; the page was never clicked", (None, True)),
    "typed_mouse": ("a click in the address bar and an address; the page was never touched", (False, False)),
    "typed_touched": ("an address typed in the bar, after a real click on the page", (None, True)),
    "reload": ("the Reload button", None),
    "back": ("the Back button", None),
    "forward": ("the Forward button", None),
    "script_back": ("history.back() from a timer; the page was never touched", (False, False)),
    "frame_click": ("a timer sets location 6.5 s after a real click inside a frame of another origin only", None),
}


class Site:
    """alpha.html and bravo.html on two ports. What a page does is set here, not in its address: the address bar stays short."""

    def __init__(self):
        self.reset()
        srv = self

        class H(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *a):
                pass

            def do_GET(self):
                u = urllib.parse.urlparse(self.path)
                q = dict(urllib.parse.parse_qsl(u.query))
                name = u.path.strip("/").removesuffix(".html")
                with srv.lock:
                    srv.log.append((time.time(), name, dict(q, purpose=self.headers.get("Sec-Purpose") or "")))
                    if name in agree.PAGES:
                        srv.served[name] = srv.served.get(name, 0) + 1
                        nth = srv.served[name]
                try:
                    if name == "redirect":
                        self.send_response(302)
                        self.send_header("Location", srv.redirect_to)
                        body, ctype = b"", "text/plain"
                    else:
                        if name in agree.PAGES:
                            body, ctype = srv.html(name, nth).encode(), "text/html"
                        elif name == "slow.css":
                            time.sleep(CSS_MS / 1000)
                            body, ctype = b"a{letter-spacing:1px}", "text/css"
                        elif name == "frame":       # on the page's own colour; it tells when it is pressed
                            body, ctype = (b"<!doctype html><body style='background:rgb(%d,%d,%d)'><script>addEventListener('mousedown',"
                                           b"function(){fetch('/frame_pressed')})</script>" % agree.PAGES["alpha"]), "text/html"
                        elif name == "go":
                            body, ctype = b"1" if q.get("k") in srv.released else b"0", "text/plain"
                        else:
                            body, ctype = b"ok", "text/plain"
                        self.send_response(200)
                    self.send_header("Content-Type", ctype)
                    self.send_header("Content-Length", str(len(body)))
                    self.send_header("Cache-Control", "no-store")
                    self.end_headers()
                    self.wfile.write(body)
                except (BrokenPipeError, ConnectionResetError):
                    pass

        self.ports = []
        for _ in range(2):
            httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
            httpd.daemon_threads = True
            threading.Thread(target=httpd.serve_forever, daemon=True).start()
            self.ports.append(httpd.server_address[1])

    def reset(self):
        self.lock, self.log, self.served, self.released = threading.Lock(), [], {}, set()
        self.pages, self.redirect_to = {}, ""

    def url(self, name, to="same"):
        return "http://%s:%d/%s.html" % ("localhost" if to == "site" else "127.0.0.1", self.ports[to == "port"], name)

    def html(self, name, nth) -> str:
        """pages[name]: {slow: from which load on its stylesheet is slow, act: script run when released or clicked,
        on: "go" (a timer sees the release) | "click", link: href, meta: refresh tag, second: colour from the 2nd load on}"""
        p = self.pages.get(name, {})
        colour = agree.PAGES[p.get("second", name) if nth > 1 else name]
        slow = p.get("slow") and nth >= p["slow"]
        tell = ("function tell(w){var a=navigator.userActivation||{};fetch('/'+(w||'acted')+'?k=%s&active='+a.isActive+'&been='+a.hasBeenActive+"
                "'&since='+(window.pressed?Date.now()-pressed:-1),{keepalive:true})};"
                "addEventListener('mousedown',function(){window.pressed=Date.now()},true);"
                "addEventListener('pagehide',function(){tell('left')});" % name)
        act = "tell();" + p["act"] if p.get("act") else ""
        run = {"click": "addEventListener('click',function(){%s});" % act,
               "go": "var go=0,iv=setInterval(function(){if(go){clearInterval(iv);%s;return}fetch('/go?k=%s').then(function(r){return r.text()})"
                     ".then(function(t){go=t=='1'})},100);" % (act, name)}.get(p.get("on"), "")
        body = "<a href='%s' style='position:fixed;inset:0;color:#fff;text-decoration:none'>%s</a>" % (p["link"], name.upper()) \
            if p.get("link") else "<iframe src='%s' style='position:fixed;left:30%%;top:30%%;width:60%%;height:60%%;border:0'></iframe>" % p["frame"] \
            if p.get("frame") else "<div style='position:fixed;inset:0;color:#fff'>%s</div>" % name.upper()
        return ("<!doctype html><html><head><title>-</title><script>fetch('/start?k=%s&n=%d&t='+Date.now(),{keepalive:true})</script>%s%s"
                "<style>html,body{margin:0;height:100%%;background:rgb(%d,%d,%d);font:bold 90px Arial}</style></head><body>%s"
                "<script>%s%s</script></body></html>"
                % (name, nth, p.get("meta", ""), "<link rel=stylesheet href='/slow.css'>" if slow else "", *colour, body, tell, run))

    def seen(self, what, k=None, since=0.0):
        with self.lock:
            return [(at, q) for at, w, q in self.log if w == what and at >= since and (k is None or q.get("k") == k)]


class Hold(agree.Agree):
    def __init__(self, args):
        super().__init__(args)
        self.site = Site()

    def button(self, which):
        """The toolbar's own button, with the mouse."""
        if self.is_chrome:
            at = {"Back": (24, 63), "Forward": (58, 63), "Reload": (92, 63)}[which]
        else:
            at = self.BUTTONS[which]
        self.hw("click", self.app.proc.pid, *at)

    def started(self, k, since, secs):
        """When the next page committed: its first script in Chrome. HiWave runs no script before the page's stylesheets
        are in, so there it is the request for the stylesheet, which it sends as it commits (within 1 ms in its log)."""
        end = time.time() + secs
        while time.time() < end:
            if not self.is_chrome:
                got = self.site.seen("slow.css", None, since)
                if got:
                    return got[0][0]
                time.sleep(0.02)
                continue
            got = self.site.seen("start", k, since)
            if got:
                return int(got[0][1]["t"]) / 1000.0
            time.sleep(0.02)
        return None

    def row(self, row, to, run):
        """Returns {held: [at least, at most] ms after the commit, ...}; old page first on screen, then `do`, then the camera."""
        s, c = self.site, "%s.%s.%d" % (row, to, run)
        s.reset()
        A, B = s.url("alpha"), s.url("bravo", to)
        set_b = "location.href=%s" % json.dumps(B)
        old, new, first, prepare, do = "alpha", "bravo", A, None, None
        go = lambda k: (lambda: s.released.add(k))  # noqa: E731
        s.pages = {"alpha": {}, "bravo": {"slow": 1}}
        if row in ("timer", "timer_old_click", "timer_fresh_click"):
            s.pages["alpha"] = {"on": "go", "act": set_b}
            wait = {"timer": None, "timer_old_click": 6.5, "timer_fresh_click": 0.3}[row]
            do = go("alpha") if wait is None else (lambda: (self.click_page(), time.sleep(wait), s.released.add("alpha")))
        elif row == "frame_click":
            s.pages["alpha"] = {"on": "go", "act": set_b, "frame": s.url("frame", "port")}
            do = lambda: (self.click_page(), time.sleep(6.5), s.released.add("alpha"))  # noqa: E731
        elif row == "link":
            s.pages["alpha"] = {"link": B}
            do = self.click_page
        elif row == "click_script":
            s.pages["alpha"] = {"on": "click", "act": set_b}
            do = self.click_page
        elif row == "meta_refresh":
            s.pages["alpha"] = {"meta": "<meta http-equiv=refresh content='7;url=%s'>" % B}
            do = lambda: None  # noqa: E731
        elif row == "redirect":
            s.redirect_to = B
            s.pages["alpha"] = {"on": "go", "act": "location.href='/redirect'"}
            do = go("alpha")
        elif row == "typed":
            do = lambda: self.type_address(B)  # noqa: E731
        elif row == "typed_mouse":
            do = lambda: self.type_address(B, mouse=True)  # noqa: E731
        elif row == "typed_touched":
            do = lambda: (self.click_page(), time.sleep(1), self.type_address(B))  # noqa: E731
        elif row == "reload":
            new, s.pages = "alpha", {"alpha": {"slow": 2, "second": "gamma"}}
            do = lambda: self.button("Reload")  # noqa: E731
        elif row in ("back", "script_back"):
            # From bravo (this origin) back to alpha (`to`), which is slow the second time.
            first, B = s.url("alpha", to), s.url("bravo")
            old, new = "bravo", "alpha"
            s.pages = {"alpha": {"slow": 2, "link": B}, "bravo": {}}
            prepare = self.click_page
            do = lambda: self.button("Back")  # noqa: E731
            if row == "script_back":
                s.pages = {"alpha": {"slow": 2, "on": "go", "act": "location.href=%s" % json.dumps(B)},
                           "bravo": {"on": "go", "act": "history.back()"}}
                prepare, do = go("alpha"), go("bravo")
        elif row == "forward":
            # alpha -> bravo -> Back -> Forward to bravo (`to`), which is slow the second time.
            s.pages = {"alpha": {"link": B}, "bravo": {"slow": 2}}

            def prepare():
                self.click_page()
                self.wait_page(c, "bravo")
                self.button("Back")
            do = lambda: self.button("Forward")  # noqa: E731

        if not self.open_url(c, first, {"OFF": ",BackForwardCache"} if self.is_chrome else None):
            return {"says": "the first page did not come"}
        if prepare:
            prepare()
            time.sleep(0.5)
            if not self.wait_page(c, old):
                return {"says": "not set up: the old page did not come"}
        self.hw("move", self.app.proc.pid, int(self.window["w"] * 0.6), int(self.window["h"] * 0.6))
        shots_dir = self.out / c
        shutil.rmtree(shots_dir, ignore_errors=True)
        t0 = time.time()
        cam = agree.Camera(self.window["id"], shots_dir)
        time.sleep(0.4)
        try:
            self.t_input = None
            do()
            t_in = self.t_input or time.time()
            commit = self.started(new, t0, 12)
            gone, end = None, (commit or 0) + CSS_MS / 1000 + 1.5
            while commit and time.time() < end and (gone is None or time.time() - gone < 0.8):
                time.sleep(0.05)
                with cam.lock:
                    last = max(cam.shots) if cam.shots else None
                if last and last[0] > commit and gone is None and self.shows(last[1]) != old:
                    gone = time.time()
        finally:
            shots = cam.stop()
        if not commit:
            return {"says": "not set up: the next page never started"}
        return self.read(row, c, shots, old, commit, t_in)

    @staticmethod
    def shows(path):
        return agree.which_page(driver.open_srgb(path).convert("RGB"))[0]

    def read(self, row, c, shots, old, commit, t_in):
        from PIL import Image
        rows, prev = [], None
        for t, p in shots:
            key = Image.open(p).convert("RGB").tobytes()
            if key != prev:
                prev, page, kept = key, self.shows(p), p
                bar = Image.open(p).convert("RGB")
                bar = bar.crop((0, 0, bar.width, int(bar.width * 0.105)))
                strip = p.with_name("bar-" + p.name)
                bar.resize((bar.width * 3, bar.height * 3), Image.LANCZOS).save(strip)
                r = subprocess.run([str(self.ocr), str(strip)], capture_output=True, text=True)
                strip.unlink()
                addr = agree.address_in([dict(w, h=w["h"] / 3) for w in json.loads(r.stdout.splitlines()[0])["words"]])
            rows.append({"t": t, "page": page, "addr": addr, "file": kept.name})
        ms = lambda t: round((t - commit) * 1000)  # noqa: E731
        olds = [r["t"] for r in rows if r["page"] == old]
        after = [r for r in rows if r["t"] > max(olds or [0])]
        left = [q for what in ("left", "acted") for at, q in self.site.seen(what, old) if at <= commit + 1]    # acted: as it set off
        out = {"held": [ms(max(olds)) if olds else None, ms(after[0]["t"]) if after else None],
               "then": after[0]["page"] if after else "still the old page",
               "input_to_commit_ms": round((commit - t_in) * 1000),
               "old_page_said": {k: left[-1][k] for k in ("active", "been", "since")} if left else None,
               "timeline": self.timeline(rows, commit), "pictures": len(rows),
               "loads": {k: self.site.served.get(k, 0) for k in ("alpha", "bravo")},
               "prefetched": any(q["purpose"] for _, w, q in self.site.log if w in agree.PAGES), "says": ""}
        want = ROWS[row][1]
        if want is not None and not self.is_chrome:
            out["note"] = "the page cannot report its activation here (no navigator.userActivation): the row is as driven"
        elif want is not None:
            said = left[-1] if left else {}
            if any(x is not None and said.get(k) != str(x).lower() for k, x in zip(("active", "been"), want)):
                out["says"] = "not set up: the old page's activation was %s" % out["old_page_said"]
        if row == "frame_click" and not self.is_chrome:
            if not self.site.seen("frame_pressed"):
                out["says"] = "not set up: the press was not in the frame"
        elif row == "frame_click" and not (self.site.seen("frame_pressed") and out["old_page_said"] and out["old_page_said"]["since"] == "-1"):
            out["says"] = "not set up: the press was not in the frame alone"
        keep = {r["file"] for i, r in enumerate(rows) if i == 0 or r["page"] != rows[i - 1]["page"] or r["addr"] != rows[i - 1]["addr"]}
        for _, p in shots:
            if p.name not in keep:
                p.unlink()
        return out

    def go(self, rows, tos, runs):
        saved = self.out / "hold.json"      # a stopped job goes on where it was: what it measured is not measured again
        table = json.loads(saved.read_text()) if saved.exists() else {}
        for run in range(1, runs + 1):
            for row in rows:
                for to in tos if row != "reload" else ("same",):
                    k = "%s/%s" % (row, to)
                    if any(o.get("run") == run and "held" in o and not o["says"] for o in table.get(k, [])):
                        print("%-24s run %d  already measured" % (k, run), flush=True)
                        continue
                    try:
                        out = self.row(row, to, run)
                    finally:
                        self.close_page()
                    table[k] = [o for o in table.get(k, []) if o.get("run") != run] + [dict(out, run=run)]
                    print("%-24s run %d  held %s ms after the commit, then %s  %s  %s" % (
                        k, run, "-".join(str(x) for x in out.get("held", ["?"])), out.get("then"), out["says"],
                        json.dumps(out.get("old_page_said"))), flush=True)
                    print("      %s" % " | ".join(out.get("timeline", [])), flush=True)
                    saved.write_text(json.dumps(table, indent=1))
        return 0


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--app", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--rows", default=",".join(ROWS))
    ap.add_argument("--to", default="same,port,site")
    ap.add_argument("--runs", type=int, default=2)
    ap.add_argument("--hwdrive")
    a = ap.parse_args()
    h = Hold(a)
    if h.is_chrome:
        print("Chrome's back/forward cache is off (--disable-features=BackForwardCache)", flush=True)
    driver.install_stop_signals()
    try:
        return h.go(a.rows.split(","), a.to.split(","), a.runs)
    except driver.HidUnsafe as e:
        print("STOP", e, flush=True)
        return 3
    finally:
        driver.ignore_stop_signals()
        h.close_page()


if __name__ == "__main__":
    sys.exit(main())
