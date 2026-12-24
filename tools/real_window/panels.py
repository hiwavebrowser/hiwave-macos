"""The toolbar's panels, opened and closed with real clicks and keys, each judged in its own place by its own words.

    panels.py take <app> <out> <label> [--downloads-only]   drives the window; pictures before, open and closed; exits 1 when one fails
    panels.py judge <dir>                  judges the pictures of an earlier run again

A panel shows when its words are read where it belongs (under the toolbar at the right edge; the drawer: the right edge,
whole height), were not there before, and are gone once it is closed. Any large change used to count: a highlight that
moved in the sidebar then passed for the Shield panel. The small Downloads panel has no button in the toolbar, so the
check calls its own toggle; a person gets to the downloads through the menu button's drawer, which is a row of its own.
"""
from __future__ import annotations

import argparse
import json
import pathlib
import re
import subprocess
import sys
import time

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

# name: (words, left edge from the window's right, top, bottom from the top; None: to the window's end)
PANELS = {
    "shield": ("shield off everywhere", 330, 120, 480),
    "history": ("search history", 430, 120, 600),
    "downloads": ("no downloads yet", 430, 120, 600),
    "drawer": ("recent downloads", 260, 30, None),
}
DOWNLOADS_AT = 9.0      # seconds after the toolbar's page has run: long enough for the picture before
DOWNLOADS_JS = "setTimeout(function(){toggleDownloadsPanel()},%d)" % (DOWNLOADS_AT * 1000)


def plain(t: str) -> str:
    return re.sub(r"[^a-z]+", " ", t.lower()).strip()


def words_at(words: list, name: str, size: tuple) -> bool:
    """The panel's words are read inside its place. words: [{t, x, y, w, h}] in window points."""
    want, left, top, bottom = PANELS[name]
    W, H = size
    return any(want in plain(w["t"]) and w["x"] >= W - left and top <= w["y"] and w["y"] + w["h"] <= (bottom or H) for w in words)


def verdict(name: str, before: list, opened: list, closed: list, size: tuple) -> str:
    """"" when the panel opened where it belongs and closed again; otherwise what a person would say."""
    if words_at(before, name, size):
        return "it was open before anything was pressed"
    if not words_at(opened, name, size):
        want = PANELS[name][0]
        strayed = any(want in plain(w["t"]) for w in opened)
        return "it shows in the wrong place" if strayed else "it does not show"
    return "it stays after it was closed" if words_at(closed, name, size) else ""


def read(ocr, path) -> list:
    r = subprocess.run([str(ocr), str(path)], capture_output=True, text=True)
    return json.loads(r.stdout.splitlines()[0])["words"]


def judge(d: pathlib.Path, ocr) -> int:
    from PIL import Image
    red = n = 0
    for p in sorted(d.glob("p.*.2open.png")):
        stem = p.name[2:-len(".2open.png")]
        tag, name = stem.rsplit(".", 1)
        name = {"menu": "drawer"}.get(name, name)       # the first runs' name for it
        if name not in PANELS:
            continue
        shots = [d / ("p.%s.%s.png" % (stem, s)) for s in ("1before", "2open", "3closed")]
        bad = verdict(name, *(read(ocr, s) for s in shots), Image.open(p).size)
        n, red = n + 1, red + bool(bad)
        print("%-34s %-10s %s" % (tag, name, "FAIL  " + bad if bad else "ok"), flush=True)
    print("%d of %d fail" % (red, n))
    return 1 if red or not n else 0


def take(a) -> int:
    import driver

    class Panels(driver.Driver):
        def shot(self, name):
            time.sleep(0.1)
            return self.capture("p", name)[0]

        def away(self):
            self.hw("move", self.app.proc.pid, int(self.win["w"] * .6), int(self.win["h"] * .9))
            time.sleep(.6)

        def panel(self, tag, name, open_, close, wait=1.2):
            self.away()
            self.shot("%s.%s.1before" % (tag, name))
            open_()
            time.sleep(wait)
            self.shot("%s.%s.2open" % (tag, name))
            close()
            time.sleep(1.2)
            self.away()
            self.shot("%s.%s.3closed" % (tag, name))

        def start(self, tag, page, real, js=None):
            env = {"HIWAVE_VIEW_PER_TAB": "1" if real else "0"}
            if js:
                env["HIWAVE_RUSTKIT_CHROME_EVAL"] = js
            if not self.open_page(tag, "panel_%s.html" % page, env=env):
                return False
            self.win = self.hw("window", self.app.proc.pid)[1]
            return True

        def click(self, x, y):
            return lambda: self.hw("click", self.app.proc.pid, x, y)

        def go(self, page, real):
            tag0 = "%s.%s.%s" % (a.label, page, "realtabs" if real else "oneview")
            if not self.start(tag0, page, real):
                return
            time.sleep(1.5)
            pid, w = self.app.proc.pid, self.win["w"]
            for when in ("onetab", "afterswitch"):
                tag = tag0 + "." + when
                if when == "afterswitch":
                    self.hw("key", pid, 17, "cmd")
                    time.sleep(1.2)
                    self.hw("type", pid, "%s/panel_%s.html?2" % (self.fixture.base, page))
                    self.hw("key", pid, 36)
                    time.sleep(2)
                    self.hw("key", pid, 48, "ctrl")
                    time.sleep(1.5)
                self.panel(tag, "shield", self.click(w - 78, 100), self.click(w - 78, 100))
                self.panel(tag, "history", *[lambda: self.hw("key", pid, 16, "cmd")] * 2)
                if when == "afterswitch":
                    self.panel(tag, "drawer", self.click(w - 28, 100), self.click(w - 28, 55))
            self.close_page()

        def downloads(self, page, real):
            """No button opens it: its own toggle runs DOWNLOADS_AT after the toolbar's page did. Closed with a click beside it."""
            tag = "%s.%s.%s.onetab" % (a.label, page, "realtabs" if real else "oneview")
            if self.start(tag + ".dl", page, real, DOWNLOADS_JS):
                self.panel(tag, "downloads", lambda: None, self.click(int(self.win["w"] * .6), 55), DOWNLOADS_AT + 1.5)
            self.close_page()

    out = pathlib.Path(a.out)
    d = Panels(argparse.Namespace(app=a.app, out=a.out, hwdrive=None))
    print(a.label, a.app, json.dumps(d.pre), flush=True)
    ocr = out / "ocr"
    r = subprocess.run(["swiftc", "-O", "-o", str(ocr), str(HERE / "ocr.swift")], capture_output=True, text=True)
    if r.returncode:
        sys.exit("ocr did not compile:\n" + r.stderr[-2000:])
    driver.install_stop_signals()
    try:
        for page in ("light", "dark"):
            for real in (False, True):
                for run in ((d.downloads,) if a.downloads_only else (d.go, d.downloads)):
                    try:
                        run(page, real)
                    except driver.HidUnsafe as e:
                        print("STOP", e, flush=True)
                        return 3
                    finally:
                        d.close_page()
    finally:
        driver.ignore_stop_signals()
        d.close_page()
    return judge(out, ocr)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    t = sub.add_parser("take")
    for x in ("app", "out", "label"):
        t.add_argument(x)
    t.add_argument("--downloads-only", action="store_true")
    j = sub.add_parser("judge")
    j.add_argument("dir")
    j.add_argument("--ocr", required=True, help="the compiled ocr.swift")
    a = ap.parse_args()
    return take(a) if a.cmd == "take" else judge(pathlib.Path(a.dir), a.ocr)


if __name__ == "__main__":
    sys.exit(main())
