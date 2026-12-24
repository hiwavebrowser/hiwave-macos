"""A person's tour of recorded pages in the real app window, each step held against Chrome 148's picture of the same step.

    tour.py take --app <hiwave | Chrome binary> --hars DIR --out DIR [--pages wikipedia,...]
    tour.py judge --ours DIR --chrome DIR --accepted tour_accepted.json [--old DIR] [--learn]

`take` replays a recording offline (tools/replay/server.py; a request it does not hold is answered 404, never sent on),
or, with --local, serves it as a local site (local_copy.py) for a finished app, which has no replay proxy; it then
drives the window with hwdrive as a person does and keeps one picture of the page area per step, plus the pictures taken
while it scrolls. Targets are found by the words on screen, so a step only works when its text can be read. `judge`
compares (pictures.py) and writes, for each step that got worse: ours, Chrome's, a marked diff, and a sentence. Chrome's
pictures change only when the recording, the steps or Chrome change, so a merge check takes ours alone. --old names a run
of an earlier app: what that one shows as well is not a new fault.
"""
from __future__ import annotations

import argparse
import gzip
import json
import pathlib
import re
import shutil
import subprocess
import sys
import time

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import agree  # noqa: E402
import driver  # noqa: E402
import pictures  # noqa: E402

VIEW = (1200, 700)      # the page area both browsers get, in points
SERVER = HERE.parent / "replay" / "server.py"
LOCAL = SERVER.with_name("local_copy.py")

HOLD = re.compile(r"Content thread hold .*?entry=\S* ?ms=(?:[5-9]\d|\d{3,})\b")
LOADED = re.compile(r"Navigation finished")

# (recording, start page, [(step name, action, argument)])
PAGES = {
    "wikipedia": ("wikipedia-scroll/chrome.har.gz", None, [
        ("rest", "wait", 0), ("wheel", "wheel", 900), ("bottom", "bottom", 0), ("top", "top", 0),
        ("zoom", "zoom", 2), ("unzoom", "zoom", 0), ("select", "select", 0)]),
    "github": ("github-products/chrome.har.gz", None, [
        ("rest", "wait", 0), ("menu", "click", "Products"), ("closed", "escape", 0), ("wheel", "wheel", 1400),
        ("bottom", "bottom", 0)]),
    "apple": ("apple-flyout/chrome.har.gz", None, [
        ("rest", "wait", 0), ("hover", "hover", "Mac"), ("wheel", "wheel", 1200), ("bottom", "bottom", 0)]),
    "news": ("cnn-home/chrome.har.gz", None, [
        ("rest", "wait", 0), ("consent", "click", "Agree"), ("wheel", "wheel", 900)]),
    "shop": ("walmart-home/chrome.har.gz", None, [
        ("rest", "wait", 0), ("menu", "click", "Departments"), ("closed", "escape", 0), ("wheel", "wheel", 1200)]),
    # Our own pages, for the kinds of page we hold no recording of.
    "mail": (None, "tour_mail.html", [
        ("rest", "wait", 0), ("message", "click", "Library desk 3"), ("menu", "click", "Options"),
        ("search", "click", "Search messages"), ("typed", "type", "ferry")]),
    "map": (None, "tour_map.html", [
        ("rest", "wait", 0), ("drag", "select", 0), ("wheel", "wheel", 300), ("resize", "resize", (1000, 640))]),
    "feed": (None, "tour_feed.html", [
        ("rest", "wait", 0), ("wheel", "wheel", 1500), ("bottom", "bottom", 0), ("top", "top", 0)]),
    "google": ("google-suggest/chrome.har.gz", None, [
        ("rest", "wait", 0), ("typed", "type", "weather")]),
}


class Replay:
    """The recording, answered through a proxy, or (local) as a site of this machine; `home` is the page to open."""

    def __init__(self, har_gz: pathlib.Path, work: pathlib.Path, scale="0", local=False):
        self.har = work / "site.har"
        with gzip.open(har_gz, "rt", encoding="utf-8") as f:
            text = f.read()
        self.har.write_text(text)
        entries = json.loads(text)["log"]["entries"]
        self.home = next(e["request"]["url"] for e in entries if e["response"]["status"] == 200
                         and "html" in (e["response"].get("content", {}).get("mimeType") or ""))
        self.misses = work / "misses.txt"
        self.misses.unlink(missing_ok=True)
        how = [str(LOCAL), str(self.har)] if local else [str(SERVER), str(self.har), "--time-scale", scale]
        self.proc = subprocess.Popen([sys.executable, *how, "--port", "0", "--miss-log", str(self.misses)], stdout=subprocess.PIPE,
                                     stderr=open(work / "server.log", "w"), text=True, cwd=str(SERVER.parent))
        m = re.search(r"(http://127\.0\.0\.1:\d+)(\S*)", self.proc.stdout.readline())
        if not m:       # without the proxy the page would load live
            self.close()
            raise RuntimeError("the replay server did not start; see %s" % (work / "server.log"))
        self.proxy = None if local else m.group(1)
        if local:
            self.home = m.group(0)

    def close(self):
        self.proc.terminate()
        self.proc.wait(10)
        self.har.unlink(missing_ok=True)    # recorded cookies do not outlive the page


class Tour(agree.Agree):
    CHECKS = list(PAGES)

    def __init__(self, args):
        super().__init__(args)
        self.hars = pathlib.Path(args.hars).expanduser()
        self.local = args.local
        self.area = None
        self.taken = {}

    def picture(self, c):
        """The page area now (PIL, one pixel per point) from a capture of the window."""
        img, scale, win = self.capture(c, "win")
        x, y, w, h = self.area
        return img.convert("RGB").crop(tuple(int(v * scale) for v in (x, y, x + w, y + h))).resize((w, h))

    def fit(self, c):
        """Size the window so the page area is VIEW, measured on a page of one flat colour."""
        if not self.open_url(c, self.pages.url("alpha"), {"HIWAVE_TEST_SIDEBAR": "closed"}):   # as start() opens it
            return False
        for _ in range(3):
            img, scale, win = self.capture(c, "fit")
            import numpy as np
            a = np.asarray(img.convert("RGB")).astype(int)
            on = (abs(a - np.array(agree.PAGES["alpha"])).max(axis=2) <= 90)     # the browser's own shadow lies on the first rows
            ys, xs = np.nonzero(on.mean(axis=1) > 0.5)[0], np.nonzero(on.mean(axis=0) > 0.5)[0]
            box = [int(round(v / scale)) for v in (xs[0], ys[0], xs[-1] + 1 - xs[0], ys[-1] + 1 - ys[0])]
            self.area = tuple(box)
            if (box[2], box[3]) == VIEW:
                break
            self.size = (win["w"] + VIEW[0] - box[2], win["h"] + VIEW[1] - box[3])
            self.hw("resize", self.app.proc.pid, *self.size)
            time.sleep(1.2)
        self.close_page()
        area, self.area = self.area, None
        if self.open_url(c, self.pages.url("scheme"), {"HIWAVE_TEST_SIDEBAR": "closed"}):
            self.expect(c, "it asks for light pages", self.now_shows(c) == "bravo", self.now_shows(c))
        self.area = area
        ok = self.expect(c, "the page area is %dx%d" % VIEW, (box[2], box[3]) == VIEW, str(box))
        self.close_page()
        return ok

    def start(self, c, url, proxy):
        env = {"PROXY" if self.is_chrome else "HIWAVE_REPLAY_PROXY": proxy} if proxy else {}
        env["HIWAVE_TEST_SIDEBAR"] = "closed"
        if self.local:
            env["OFFLINE"] = "1"        # Chrome: no address but this machine's, and its network log is read afterwards
        self.settled = lambda: True
        if not self.open_url(c, url, env):
            return False
        self.hw("resize", self.app.proc.pid, *self.size)
        self.hw("move", self.app.proc.pid, self.area[0] + 3, self.area[1] + VIEW[1] - 3)
        self.settle(c, 20)
        return True

    def now_shows(self, c):
        """open_url's wait: a page is there (on the fit page its colour, on a recorded page anything drawn)."""
        if self.area is None or getattr(self, "settled", None) is None:
            return super().now_shows(c)
        return "page" if pictures.flat_share(self.picture(c)) < 0.97 else "blank"

    def answers(self, c, limit=60.0):
        """Seconds until ours has finished loading and has had no long turn for 1.5 s; None when it never does.

        github.com held the page's thread 11 to 29 s: what is clicked meanwhile waits, and a tour that goes on then
        judges a page that has not heard it. Chrome never came near this, so only our log is read.
        """
        if self.is_chrome:
            return 0.0
        t0 = seen = time.time()
        size = 0
        while time.time() - t0 < limit:
            log = self.app.log_text()
            if len(HOLD.findall(log)) != size:
                size, seen = len(HOLD.findall(log)), time.time()
            if len(LOADED.findall(log)) >= 2 and time.time() - seen >= 1.5:     # the first one is the toolbar's own page
                return round(seen - t0, 1)
            time.sleep(0.2)
        return None

    def settle(self, c, limit=6.0, still=1.2, before=None):
        """Until the page's picture stops changing for `still` seconds (a moving page: `limit`).

        With `before`, the picture an action was done on, up to 4 s are given for the first change to show.
        """
        first = time.time() + 4
        while before is not None and time.time() < first and not differs(self.picture(c), before):
            time.sleep(0.1)
        last, since, end = None, time.time(), time.time() + limit
        while time.time() < end:
            now = self.picture(c)
            if last is None or not pictures.same(now, last):
                last, since = now, time.time()
            elif time.time() - since >= still:
                return True
            time.sleep(0.15)
        return False

    def words(self, path):
        r = subprocess.run([str(self.ocr), str(path)], capture_output=True, text=True)
        return json.loads(r.stdout.splitlines()[0])["words"]

    def find(self, c, text):
        """The middle, in window points, of `text` on the page; None when it cannot be read."""
        p = self.out / "find.png"
        self.picture(c).save(p)
        hits = [(abs(len(w["t"]) - len(text)), w) for w in self.words(p) if text.lower() in w["t"].lower()]
        if not hits:
            return None
        w = min(hits, key=lambda h: (h[0], h[1]["y"]))[1]
        at = w["t"].lower().index(text.lower()) + len(text) / 2
        return self.area[0] + w["x"] + w["w"] * at / len(w["t"]), self.area[1] + w["y"] + w["h"] / 2

    def act(self, c, step, action, arg):
        """One step; pictures taken while it scrolls are judged for blank flashes. False: the step could not be done."""
        pid = self.app.proc.pid
        mid = (self.area[0] + VIEW[0] / 2, self.area[1] + VIEW[1] / 2)
        if action == "wait":
            s = self.answers(c)
            print("  the page answers %s after it was first drawn" % ("%.1f s" % s if s is not None else "NOT within 60 s"), flush=True)
            return self.expect(c, "%s: the page answers within 60 s" % step, s is not None)
        if action in ("click", "hover"):
            at = self.find(c, arg)
            if not self.expect(c, "%s: \"%s\" can be read on the page" % (step, arg), at is not None):
                return False
            self.hw("move" if action == "hover" else "click", pid, int(at[0]), int(at[1]))
        elif action in ("wheel", "bottom", "top"):
            cam = agree.Camera(self.window["id"], self.out / ("%s-%s-scroll" % (c, step)))
            if action == "wheel":
                self.hw("wheel", pid, int(mid[0]), int(mid[1]), -arg / 60.0, 60, 16)
            else:
                last = None
                for _ in range(60):
                    self.hw("wheel", pid, int(mid[0]), int(mid[1]), -150 if action == "bottom" else 150, 30, 16)
                    now = self.picture(c)
                    if last is not None and pictures.same(now, last):
                        break
                    last = now
            time.sleep(0.4)
            self.motion(c, step, cam.stop())
        elif action == "type":
            self.hw("click", pid, int(mid[0]), int(self.area[1] + VIEW[1] * 0.42)) if arg.startswith("@") else None
            self.hw("type", pid, arg.lstrip("@"))
        elif action == "zoom":
            for _ in range(arg):
                self.hw("key", pid, 24, "cmd")
                time.sleep(0.3)
            if not arg:
                self.hw("key", pid, 29, "cmd")
        elif action == "select":
            self.hw("drag", pid, int(self.area[0] + 330), int(self.area[1] + 260), int(self.area[0] + 900), int(self.area[1] + 400))
        elif action == "escape":
            self.hw("key", pid, 53)
        elif action == "resize":
            self.hw("resize", pid, self.size[0] + arg[0] - VIEW[0], self.size[1] + arg[1] - VIEW[1])
        return True

    def motion(self, c, step, shots):
        """Blank flashes among the pictures taken while the page moved. Report the count; keep the worst picture."""
        from PIL import Image
        x, y, w, h = self.area
        shares = []
        for _, p in shots:
            img = Image.open(p).convert("RGB")
            k = img.width / float(self.window["w"]) if self.window else 1
            shares.append(pictures.flat_share(img.crop(tuple(int(v * k) for v in (x, y, x + w, y + h)))))
        bad = pictures.flashes(shares)
        for i, (_, p) in enumerate(shots):
            if i not in bad[:3]:
                p.unlink()
        self.expect(c, "%s: no blank flash while it scrolls" % step, not bad,
                    "%d of %d pictures were blank between two that were not%s" % (
                        len(bad), len(shots), "; first: %s" % shots[bad[0]][1] if bad else ""))

    def page(self, name):
        c = name
        if self.area is None and not self.fit("fit"):
            return
        har, url, steps = PAGES[name]
        work = self.out / ("replay-" + name)
        work.mkdir(exist_ok=True)
        rep = Replay(self.hars / har, work, local=self.local) if har else None
        try:
            if not self.start(c, rep.home if rep else self.pages.url(url[:-5]), rep and rep.proxy):
                return
            for step, action, arg in steps:
                before = None if action in ("wait", "wheel", "bottom", "top", "resize") else self.picture(c)
                done = self.act(c, step, action, arg)
                still = self.settle(c, before=before)
                p = self.out / ("%s.%s.png" % (name, step))
                self.picture(c).save(p)
                self.taken["%s/%s" % (name, step)] = {"done": bool(done), "still": still, "picture": p.name,
                                                      "words": self.words(p)}
            self.expect(c, "the app is still running", self.app.alive())
        finally:
            (self.out / "tour.json").write_text(json.dumps(self.taken))     # a later page that breaks loses only itself
            self.close_page()
            if rep:
                rep.close()


def take(a) -> int:
    t = Tour(a)
    names = [n for n in a.pages.split(",") if n]

    class Check:        # driver.run reads the docstring of each check
        def __init__(self, n):
            self.n, self.__doc__ = n, "a tour of %s" % n

        def __call__(self):
            t.page(self.n)
    for n in names:
        object.__setattr__(t, n, Check(n))
    driver.install_stop_signals()
    try:
        rc = driver.Driver.run(t, names)
    finally:
        driver.ignore_stop_signals()
        t.close_page()
    return rc


def differs(a, b) -> bool:
    return changed(a, b) > 0.0002


def changed(a, b) -> float:
    """The share of the page's pixels that differ; 1 when the pictures are not the same size."""
    import numpy as np
    x, y = (np.asarray(i.convert("RGB")).astype(int) for i in (a, b))
    return float((abs(x - y).max(axis=2) > 24).mean()) if x.shape == y.shape else 1.0


def nothing_happened(ours: tuple, chrome: tuple) -> bool:
    """The step changed Chrome's page and left ours as it was; each is (picture before, picture after)."""
    c = changed(*chrome)
    return c > 0.0003 and changed(*ours) < c / 10


def measure(ours: pathlib.Path, chrome: pathlib.Path, pages=PAGES) -> dict:
    """{step: compare()'s result, or None where ours could not do a step Chrome did}; writes the marked pictures."""
    from PIL import Image
    theirs = json.loads((chrome / "tour.json").read_text())
    mine = json.loads((ours / "tour.json").read_text()) if (ours / "tour.json").exists() else {}     # no page ever came: no step was done
    out, last = {}, None
    for k, c in theirs.items():
        m, prev, last = mine.get(k), last, k
        if not c["done"] or k.split("/")[0] not in pages:
            continue
        if m is None or not m["done"]:
            out[k] = None
            continue
        po, pc = Image.open(ours / m["picture"]), Image.open(chrome / c["picture"])
        out[k] = pictures.compare(po, pc, m["words"], c["words"])
        if prev and prev.split("/")[0] == k.split("/")[0] and mine.get(prev):
            out[k]["dead"] = nothing_happened((Image.open(ours / mine[prev]["picture"]), po),
                                              (Image.open(chrome / theirs[prev]["picture"]), pc))
        pictures.diff_picture(po, pc, out[k]["marks"], ours / ("%s.diff.png" % k.replace("/", ".")))
    return out


def learn(runs: list) -> dict:
    """What is normal, from several runs of ONE build: per step the worst value and how far the runs lay apart."""
    out = {}
    for k in runs[0]:
        rs = [r.get(k) for r in runs]
        if any(r is None for r in rs):
            out[k] = {"done": False}
            continue
        out[k] = {"accepted": {m: max(r[m] for r in rs) for m in pictures.MARGIN},
                  "dead": any(r.get("dead") for r in rs),
                  "spread": {m: round(max(r[m] for r in rs) - min(r[m] for r in rs), 1) for m in pictures.MARGIN}}
    return out


def verdict(k: str, now: dict | None, known: dict | None) -> list:
    """Why step k fails; [] when it is no worse than known. A known difference needs a reason and an owner."""
    known = known or {}
    if now is None:
        why = [] if known.get("done") is False else ["the step could not be done in ours; Chrome did it"]
    else:
        spread = known.get("spread", {})
        margin = {m: max(v, 2 * spread.get(m, 0)) for m, v in pictures.MARGIN.items()}
        why = pictures.worse(now, known.get("accepted"), margin)
        if now.get("dead") and not known.get("dead"):
            why.insert(0, "nothing happened in ours; the same step changed Chrome's page")
    known_differs = known.get("done") is False or known.get("dead") or any(v > pictures.MARGIN[m] for m, v in known.get("accepted", {}).items())
    if known_differs and not (known.get("why") and known.get("owner")):
        why.append("its known difference has no reason or no owner in tour_accepted.json")
    return why


def with_old(known: dict, old: dict) -> dict:
    """The accepted numbers, and for an app of an older line also what its predecessor shows: the worse of the two."""
    out = {k: dict(v) for k, v in known.items()}
    for k, o in old.items():
        v = out.setdefault(k, {})
        acc = v.get("accepted", {})
        if o is None:
            v["done"] = False
        else:
            v["accepted"] = {m: max(acc.get(m, 0), o[m]) for m in pictures.MARGIN}
            v["dead"] = bool(v.get("dead") or o.get("dead"))
        if o is None or v["dead"] or any(v["accepted"][m] > max(acc.get(m, 0), pictures.MARGIN[m]) for m in pictures.MARGIN):
            v.setdefault("why", "the older app shows it too")
            v.setdefault("owner", "--old")
    return out


def blind(known: dict | None) -> bool:
    """The step already differs so much that a new break in it could go unseen: it guards nothing until that is fixed."""
    return bool(known) and (known.get("done") is False or known.get("accepted", {}).get("missing", 0) >= 40)


def judge(a) -> int:
    runs = [measure(pathlib.Path(o), pathlib.Path(a.chrome), a.pages.split(",")) for o in a.ours.split(",")]
    acc = pathlib.Path(a.accepted)
    known = json.loads(acc.read_text()) if acc.exists() else {}
    if a.old:
        known = with_old(known, measure(pathlib.Path(a.old), pathlib.Path(a.chrome), a.pages.split(",")))
    if a.learn:
        new = learn(runs)
        for k, v in new.items():        # reasons and owners written by hand stay
            v.update({x: known[k][x] for x in ("why", "owner") if x in known.get(k, {})})
        acc.write_text(json.dumps(new, indent=1, sort_keys=True) + "\n")
        print("learned %d steps from %d runs -> %s" % (len(new), len(runs), acc))
        return 0
    red = old = unseen = 0
    for k, now in runs[0].items():
        bad = verdict(k, now, known.get(k))
        kept = not bad and bool(known.get(k, {}).get("why"))
        red, old, unseen = red + bool(bad), old + kept, unseen + (kept and blind(known[k]))
        print("%-5s %-20s %s" % ("FAIL" if bad else "known" if kept else "ok", k,
                                 "  ".join("%s %.1f" % (x, now[x]) for x in pictures.MARGIN) if now else ""))
        if kept:
            print("       %s [%s]" % (known[k]["why"], known[k]["owner"]))
        for b in bad:
            print("       %s" % b)
    print("%d of %d steps fail; %d differ from Chrome as already known, %d of those too much to show a new break" % (
        red, len(runs[0]), old, unseen))
    return 1 if red else 0


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    t = sub.add_parser("take")
    t.add_argument("--app", required=True)
    t.add_argument("--hars", required=True)
    t.add_argument("--out", required=True)
    t.add_argument("--pages", default=",".join(PAGES))
    t.add_argument("--hwdrive")
    t.add_argument("--local", action="store_true", help="serve recordings as a local site: for a finished app, and for Chrome beside it")
    j = sub.add_parser("judge")
    j.add_argument("--ours", required=True)
    j.add_argument("--chrome", required=True)
    j.add_argument("--accepted", default=str(HERE / "tour_accepted.json"))
    j.add_argument("--old", help="a run of an earlier app: what it shows as well is not a new fault")
    j.add_argument("--pages", default=",".join(PAGES), help="the pages the run took")
    j.add_argument("--learn", action="store_true", help="write --accepted from the runs in --ours (comma-separated, one build)")
    a = ap.parse_args()
    return take(a) if a.cmd == "take" else judge(a)


if __name__ == "__main__":
    sys.exit(main())
