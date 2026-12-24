"""The window and the address bar agree: at every moment of a navigation the picture is the page the address bar names.

    agree.py --app <hiwave | Chrome binary> --out DIR [--cases link,back,...]

The same keys and clicks (hwdrive), the same local pages and the same judge for HiWave and Chrome 148. The window is
captured without a pause (two overlapping `screencapture -l` loops, about 15-20 pictures a second) from before the input
until the new page has settled. In each picture the address is READ from the address bar's pixels (ocr.swift) and the
page is known by its flat colour. A picture where one page is under another page's address is a mismatch; its length is
the time from the first such capture to the first one after it that agrees.

A typed address may stand over the old page until the new document arrives (Chrome shows it at once): measured, no
failure. Every page says which one it is in its own colour, so a blank window is neither page: measured too.
"""
from __future__ import annotations

import argparse
import http.server
import json
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import driver  # noqa: E402

PAGES = {"alpha": (200, 40, 40), "bravo": (30, 140, 60), "gamma": (40, 70, 200)}
SHOT_LOOPS = 2
LIMIT_MS = 150      # longest mismatch that is not a failure: two captures
SLACK_MS = 300      # ...or this much longer than Chrome 148's own, where Chrome too keeps the old picture up
CHROME_MS = HERE / "agree_chrome148.json"   # {row: ms}: how long Chrome 148 shows the old page under the new address


def limit_for(row: str, chrome: dict) -> float:
    return max(LIMIT_MS, chrome[row] + SLACK_MS) if chrome.get(row) else LIMIT_MS


def closed_port() -> int:
    """A port of this machine nobody listens on (port 9 and its like are refused by Chrome before it connects)."""
    import socket
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


# What an old page can be stuck in that no script stop between two calls ends. A press on the page reports /started, and
# the work begins 200 ms later; until then the page reports /tick every 100 ms, so silence means it is stuck.
HANGS = {
    "xhr": "var x=new XMLHttpRequest();x.open('GET','/no-answer',false);try{x.send()}catch(e){}",
    "layout": ("var h='';for(var i=0;i<20000;i++)h+='<p>row '+i+' <b>some words here</b></p>';var d=document.createElement('div');"
               "d.style.cssText='position:absolute;left:-9999px;width:600px';d.innerHTML=h;document.body.appendChild(d);"
               "for(var k=0;k<800;k++){d.style.width=(500+k%200)+'px';d.offsetHeight}"),
    "regexp": "/^(a+)+$/.test('a'.repeat(42)+'!')",
}


# How the stuck page is left; `_site`: the next page is another site (localhost, not 127.0.0.1), which Chrome runs in
# another process.
# The address bar and Back are used with the mouse; `_keys` is Cmd+L and Cmd+[.
HANG_WAYS = ("typed", "back", "tab", "link", "typed_site", "back_site", "tab_site", "link_site", "typed_keys_site", "back_keys_site")
HANG_CASES = ["hang_%s_%s" % (k, h) for k in HANGS for h in HANG_WAYS]


def page_html(name: str, q: dict) -> str:
    """One flat-coloured page: its whole area is a link to `to`; `busy` keeps its script working in slices of that many ms."""
    if q.get("empty"):
        return "<!doctype html><html><head><title>-</title></head><body></body></html>"
    rgb = "rgb(%d,%d,%d)" % PAGES[name]
    to = q.get("to", "")
    go = "location.href=%s" % json.dumps(to) if q.get("how") == "location" else (
        "window.open(%s)" % json.dumps(to) if q.get("how") == "open" else "")
    link = "<a id=a %s style='position:fixed;inset:0;color:#fff;text-decoration:none'>%s</a>" % (
        "href=%s" % json.dumps(to) if to and not go else "href='javascript:void 0'", name.upper())
    script = ""
    if go:
        script += "document.getElementById('a').onclick=function(e){e.preventDefault();%s};" % go
    if q.get("hang"):
        script += ("setInterval(function(){fetch('/tick')},100);document.addEventListener('mousedown',function(){fetch('/started');"
                   "setTimeout(function(){%s},200)},{once:true});"
                   # The press that starts the work is not a click on the link; the next one is.
                   "document.addEventListener('click',function(e){e.preventDefault()},{once:true,capture:true});" % HANGS[q["hang"]])
    if q.get("busy"):
        script += "setInterval(function(){var t=Date.now();while(Date.now()-t<%d);},%d);" % (int(q["busy"]), int(q["busy"]) + 20)
    return ("<!doctype html><html><head><title>-</title>%s<style>html,body{margin:0;height:100%%;background:%s;"
            "font:bold 90px Arial}</style></head><body>%s<script>%s</script></body></html>"
            % ("<link rel=stylesheet href='/slow.css?ms=%s'>" % q["css"] if q.get("css") else "", rgb, link, script))


class Pages:
    """/alpha.html?wait=ms (before the headers) &stall=ms (headers and half the body, then a pause) &css=ms (a slow
    stylesheet) &busy=ms (its script works in slices of that length) &hang=xhr|layout|regexp &to=<url> &how=location|open
    &empty=1 (nothing to draw) &fail=error (500, no body) | cut (the connection closes inside the body)."""

    def __init__(self):
        srv = self
        self.log = []

        class H(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *a):
                pass

            def do_GET(self):
                u = urllib.parse.urlparse(self.path)
                q = {k: v[0] for k, v in urllib.parse.parse_qs(u.query).items()}
                srv.log.append((time.time(), self.path))
                name = u.path.strip("/").removesuffix(".html")
                try:
                    if name in PAGES:
                        time.sleep(int(q.get("wait", 0)) / 1000)
                        body, ctype = page_html(name, q).encode(), "text/html"
                    elif re.fullmatch(r"tour_[a-z]+|scheme", name):
                        body, ctype = (HERE / "pages" / (name + ".html")).read_bytes(), "text/html; charset=utf-8"
                    elif name in ("tick", "started"):
                        body, ctype = b"ok", "text/plain"
                    elif name == "no-answer":
                        time.sleep(60)
                        return
                    elif name == "slow.css":
                        time.sleep(int(q.get("ms", 0)) / 1000)
                        body, ctype = b"a{letter-spacing:1px}", "text/css"
                    else:
                        self.send_response(404)
                        self.send_header("Content-Length", "0")
                        self.end_headers()
                        return
                    fail = q.get("fail")
                    self.send_response(500 if fail == "error" else 200)
                    body = b"" if fail == "error" else body
                    self.send_header("Content-Type", ctype)
                    self.send_header("Content-Length", str(len(body) + (5000 if fail == "cut" else 0)))
                    self.send_header("Cache-Control", "no-store")
                    self.end_headers()
                    half = len(body) // 3 if q.get("stall") else len(body)
                    self.wfile.write(body[:half])
                    self.wfile.flush()
                    if half < len(body):
                        time.sleep(int(q["stall"]) / 1000)
                        self.wfile.write(body[half:])
                    if fail == "cut":
                        self.close_connection = True
                    srv.log.append((time.time(), "sent " + self.path))
                except (BrokenPipeError, ConnectionResetError):
                    pass

        self.httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
        self.httpd.daemon_threads = True
        threading.Thread(target=self.httpd.serve_forever, daemon=True).start()
        self.port = self.httpd.server_address[1]

    def url(self, name, host="127.0.0.1", **q):
        return "http://%s:%d/%s.html%s" % (host, self.port, name, "?" + urllib.parse.urlencode(q) if q else "")


class Camera:
    """Pictures of one window, one after another, from `loops` overlapping screencapture loops."""

    def __init__(self, win_id, out: pathlib.Path, loops=SHOT_LOOPS):
        self.id, self.out, self.shots, self.stop_, self.lock = win_id, out, [], False, threading.Lock()
        out.mkdir(parents=True, exist_ok=True)
        self.threads = [threading.Thread(target=self.loop, args=(i,), daemon=True) for i in range(loops)]
        for i, t in enumerate(self.threads):
            t.start()
            time.sleep(0.04)

    def loop(self, i):
        n = 0
        while not self.stop_:
            p = self.out / ("s%d-%04d.png" % (i, n))
            t0 = time.time()
            r = subprocess.run(["/usr/sbin/screencapture", "-x", "-o", "-l", str(self.id), str(p)], capture_output=True)
            if r.returncode == 0 and p.is_file():
                with self.lock:
                    self.shots.append(((t0 + time.time()) / 2, p))
            else:
                time.sleep(0.05)
            n += 1

    def stop(self):
        self.stop_ = True
        for t in self.threads:
            t.join(10)
        return sorted(self.shots)


def which_page(img) -> tuple[str, float]:
    """(page, its share of the picture), "blank" when no page's colour covers a tenth of it."""
    small = img.resize((160, 104), 0)
    raw = small.tobytes()
    px = [raw[i:i + 3] for i in range(0, len(raw), 3)]
    best = max(((sum(1 for p in px if all(abs(p[i] - c[i]) <= 24 for i in range(3))), n) for n, c in PAGES.items()))
    return (best[1], best[0] / len(px)) if best[0] > len(px) / 10 else ("blank", best[0] / len(px))


def address_in(words: list) -> str:
    """The page named by the small text of the address bar ("127.0.0.1:51234/bravo.html"), or ""."""
    for w in sorted(words, key=lambda w: w["y"]):
        m = re.search(r"\b(%s)\s*\.\s*h" % "|".join(PAGES), w["t"].lower().replace("|", "l"))     # "a|pha": how a thin l is read
        if m and w["h"] < 40:
            return m.group(1)
    return ""


def spans(rows: list, bad) -> list:
    """[(start, end, index of the first)] for runs of rows where bad(row); the end is the next good row's time."""
    out, start = [], None
    for i, r in enumerate(rows):
        if bad(r) and start is None:
            start = i
        elif not bad(r) and start is not None:
            out.append((rows[start]["t"], r["t"], start))
            start = None
    if start is not None:
        out.append((rows[start]["t"], rows[-1]["t"], start))
    return out


def mismatch(r) -> bool:
    return r["page"] in PAGES and r["addr"] in PAGES and r["page"] != r["addr"]


def judge(rows: list, typed: bool, limit_ms: float = LIMIT_MS) -> dict:
    """What a person saw. rows: [{t, addr, page}] in time order."""
    ms = lambda ss: max([round((b - a) * 1000) for a, b, _ in ss] or [0])  # noqa: E731
    bad = spans(rows, mismatch)
    blank = spans(rows, lambda r: r["page"] == "blank")
    worst = max(bad, key=lambda s: s[1] - s[0]) if bad else None
    gaps = [round((b["t"] - a["t"]) * 1000) for a, b in zip(rows, rows[1:])]
    out = {"pictures": len(rows), "longest_gap_ms": max(gaps or [0]), "mismatch_ms": ms(bad), "blank_ms": ms(blank),
           "read_address": sum(1 for r in rows if r["addr"]), "ok": True, "says": ""}
    if not rows or out["read_address"] < len(rows) * 0.6:
        out.update(ok=None, says="the address was read in only %d of %d pictures" % (out["read_address"], len(rows)))
    elif worst and not typed and out["mismatch_ms"] > limit_ms:
        r = rows[worst[2]]
        out.update(ok=False, first=worst[2], says="for %d ms the window showed the page %s under the address of %s"
                   % (out["mismatch_ms"], r["page"].upper(), r["addr"].upper()))
    elif worst:
        out["first"] = worst[2]
    return out


# Nothing but this machine can be reached (the rule nightly_sites.py uses): a recorded page is clicked and typed on, and
# the live site must never be.
OFFLINE = ["/usr/bin/sandbox-exec", "-p", '(version 1)(allow default)(deny network-outbound (remote ip "*:*"))'
           '(allow network-outbound (remote ip "localhost:*"))']


def honours_replay(binary: pathlib.Path) -> bool:
    """Whether this app reads HIWAVE_REPLAY_PROXY: only a `test-hooks` build does, and any other loads the live site."""
    return b"HIWAVE_REPLAY_PROXY" in pathlib.Path(binary).read_bytes()


class OfflineApp(driver.App):
    """HiWave on a recording, cut off from the network: through the replay proxy, refused where the app would not read
    it, or (OFFLINE) on a recording served as a local site, which any app can open."""

    def start(self):
        if not self.env.get("OFFLINE") and not (self.env.get("HIWAVE_REPLAY_PROXY") and honours_replay(self.binary)):
            raise SystemExit("%s does not read HIWAVE_REPLAY_PROXY (built without test-hooks): not run, it would load the "
                             "live site" % self.binary)
        env = dict(driver.os.environ, HOME=str(self.profile), HIWAVE_TEST_HOOKS="1", HIWAVE_TEST_SIDEBAR="open")
        env.update(self.env)
        self.log = open(self.log_path, "wb")
        self.proc = subprocess.Popen([*OFFLINE, str(self.binary)], env=env, stdout=self.log, stderr=subprocess.STDOUT,
                                     cwd=str(self.profile))
        return self


STAY_OFFLINE = HERE.parent / "parity_oracle/stay_offline.mjs"
CHROME_SH = HERE.parents[1] / "scripts/chrome.sh"


def stay_offline(do: str, *args: str, text: str = ""):
    """What the oracle's own launcher answers, so there is one place that knows how a page is kept off the network."""
    node = shutil.which("node") or "/opt/homebrew/bin/node"
    js = ("import{readFileSync}from'fs';const m=await import(process.argv[1]);const a=JSON.parse(process.argv[2]);"
          "const out=(%s);process.stdout.write(JSON.stringify(out))" % do)
    r = subprocess.run([node, "--input-type=module", "-e", js, STAY_OFFLINE.as_uri(), json.dumps(args)], input=text,
                       capture_output=True, text=True, timeout=120)
    if r.returncode:
        raise RuntimeError(next((ln for ln in r.stderr.splitlines() if re.match(r"\w*Error: ", ln)), r.stderr[-300:]))
    return json.loads(r.stdout)


def chrome_args(args: list, net_log: pathlib.Path | None) -> list:
    """The launcher's finished list: its replay one, logging to `net_log`, or its quiet one for a page of our own."""
    if net_log is None:
        return stay_offline("m.quietLaunch({args:a}).args", *args)
    # The launcher's own folder goes when node ends, which is before Chrome starts: the log goes into ours.
    out = [a for a in stay_offline("m.replayLaunch({args:a}).launch.args", *args) if not a.startswith("--log-net-log=")]
    return out + ["--log-net-log=%s" % net_log]


def left_the_machine(net_log: pathlib.Path) -> str:
    """Why this replay does not count: what it sent elsewhere, or that nobody can tell. "" when it stayed here."""
    if not net_log.exists():
        return "Chrome wrote no network log, so the replay cannot be checked"
    try:
        stray = stay_offline("m.strayTraffic(readFileSync(0,'utf8'))", text=net_log.read_text(errors="replace"))
    except (RuntimeError, OSError, subprocess.TimeoutExpired) as e:
        return str(e)
    return "the replay reached for the network: " + "; ".join(stray[:8]) if stray else ""


class ByWrapper:
    """Chrome started by scripts/chrome.sh, which gives it an empty profile and keeps it off the keychain. `pid` is
    Chrome's own: its window is found and clicked by it. What ends Chrome lets the script delete the profile."""

    def __init__(self, binary, args, log):
        self.sh = subprocess.Popen(["/bin/bash", str(CHROME_SH), *args], stdout=log, stderr=subprocess.STDOUT,
                                   env=dict(driver.os.environ, PARITY_CHROME_PATH=str(binary)))
        self.pid, end = None, time.time() + 20
        while self.pid is None and time.time() < end and self.sh.poll() is None:
            rows = subprocess.run(["ps", "-axo", "pid=,ppid=,command="], capture_output=True, text=True).stdout.splitlines()
            for pid, parent, command in (r.split(None, 2) for r in rows if len(r.split(None, 2)) == 3):
                if parent == str(self.sh.pid) and " --user-data-dir=" in command:     # the script's own switch
                    self.pid = int(pid)
            time.sleep(0.05)
        if self.pid is None:
            self.sh.terminate()
            raise SystemExit("STOP scripts/chrome.sh started no Chrome (exit code %s)" % self.sh.poll())

    returncode = property(lambda self: self.sh.returncode)

    def poll(self):
        return self.sh.poll()

    def wait(self, timeout=None):
        return self.sh.wait(timeout=timeout)

    def terminate(self):
        self.sh.terminate()

    def kill(self):
        """Chrome, not the script: killed, the script would leave Chrome running."""
        if self.sh.poll() is None:
            driver.os.kill(self.pid, 9)


class Chrome(driver.App):
    """The pinned Chrome in a real window, on a profile of its own; no keychain, no first-run or sign-in window."""

    QUIT_S = 30     # it writes the end of its network log while it quits; killed, the log is cut short

    def start(self):
        self.dir = tempfile.mkdtemp(prefix="agree-chrome-")
        recorded = self.env.get("PROXY") or self.env.get("OFFLINE")
        self.net_log = pathlib.Path(self.dir) / "net.json" if recorded else None
        self.log = open(self.log_path, "wb")
        args = ["--disable-default-apps", "--disable-extensions", "--no-pings",
                "--disable-features=Translate,OptimizationHints,AutofillServerCommunication" + self.env.get("OFF", ""),
                # Light, whatever the machine's setting: HiWave answers prefers-color-scheme with light.
                "--blink-settings=preferredColorScheme=1", "--window-size=1280,832", "--window-position=200,80"]
        if self.env.get("PROXY"):
            args += ["--proxy-server=" + self.env["PROXY"], "--ignore-certificate-errors", "--proxy-bypass-list=<-loopback>"]
        self.proc = ByWrapper(self.binary, [*chrome_args(args, self.net_log), self.env["URL"]], self.log)
        return self

    def stop(self):
        """Quit it, and end the whole run when a recorded page reached past this machine or nobody can tell."""
        if self.proc is None:
            return
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=self.QUIT_S)
            except subprocess.TimeoutExpired:
                pass            # super() kills it; a log cut short says so itself
        super().stop()
        why = left_the_machine(self.net_log) if self.net_log else ""
        shutil.rmtree(self.dir, ignore_errors=True)
        if why:
            raise SystemExit("STOP " + why)


def hang_check(kind, how):
    def check(self):
        self.hang(kind, how, 42.0 if (kind, how) == ("xhr", "typed") else 20.0)
    check.__doc__ = "An old page stuck in %s is left by %s." % (kind, how)
    return check


class Agree(driver.Driver):
    def __init__(self, args):
        super().__init__(args)
        self.pages = Pages()
        self.is_chrome = "Chrome" in str(self.binary)
        self.ocr = self.out / "ocr"
        r = subprocess.run(["swiftc", "-O", "-o", str(self.ocr), str(HERE / "ocr.swift")], capture_output=True, text=True)
        if r.returncode:
            sys.exit("ocr did not compile:\n" + r.stderr[-2000:])
        self.table = {}
        self.chrome_ms = json.loads(CHROME_MS.read_text()) if CHROME_MS.exists() else {}

    def open_url(self, c, url, env=None):
        """The browser on `url`, in front, settled."""
        if self.is_chrome:
            self.app = Chrome(self.binary, self.out, self.out / (c + ".app.log"), dict(env or {}, URL=url)).start()
        else:
            profile, seed = self.out / "profile", self.out / "profile-seed"
            if self.template is None:
                shutil.rmtree(profile, ignore_errors=True)
                profile.mkdir(parents=True)
                self.seed_profile(profile)
                shutil.rmtree(seed, ignore_errors=True)
                shutil.copytree(profile, seed, symlinks=True)
            shutil.rmtree(profile, ignore_errors=True)
            shutil.copytree(seed, profile, symlinks=True)
            state = json.loads(self.template)
            driver.set_tab_urls(state, url)
            kind = OfflineApp if {"HIWAVE_REPLAY_PROXY", "OFFLINE"} & set(env or {}) else driver.App
            app = kind(self.binary, profile, self.out / (c + ".app.log"), env)
            app.state_file.write_text(json.dumps(state))
            self.app = app.start()
        end = time.time() + 25
        while time.time() < end:
            code, self.window = self.hw("window", self.app.proc.pid)
            if code == 0 and self.window["w"] >= 600 and self.now_shows(c) != "blank":
                time.sleep(1.5)
                self.hw("activate", self.app.proc.pid)
                return True
            time.sleep(0.3)
        return self.expect(c, "the first page is on screen", False, url)

    def now_shows(self, c):
        shot = self.capture(c, "now")
        return which_page(shot[0].convert("RGB"))[0] if shot else "blank"

    # what a person does
    def click_page(self):
        w = self.window
        self.hw("click", self.app.proc.pid, int(w["w"] * 0.6), int(w["h"] * 0.6))

    def type_address(self, url, mouse=False):
        """Cmd+L, or a click in the address bar: Chrome hands Cmd+L to the page first, so on a stuck page it does nothing."""
        pid, w = self.app.proc.pid, self.window
        if mouse:
            self.hw("click", pid, *((600, 63) if self.is_chrome else (int(w["w"] * 0.55), 100)))
        else:
            self.hw("key", pid, 37, "cmd")
        time.sleep(0.4)
        self.hw("key", pid, 0, "cmd")
        self.hw("type", pid, url)
        self.t_input = time.time()
        self.hw("key", pid, 36)

    def back(self):
        self.hw("key", self.app.proc.pid, 33, "cmd")    # Cmd+[

    # HiWave's toolbar buttons, by place (the Accessibility lookup does not find them), with the sidebar open, as the app starts.
    BUTTONS = {"Back": (288, 99), "Forward": (324, 99), "Reload": (360, 99)}

    def back_button(self):
        """The toolbar's Back button, with the mouse (Cmd+[ goes to the page first in Chrome)."""
        at = None if self.is_chrome else self.back_at
        self.hw("click", self.app.proc.pid, *(at or (24, 63)))

    def find_back(self):
        """Where HiWave's Back button is, looked up before the page is stuck."""
        self.back_at = self.BUTTONS["Back"]
        return True

    def forward(self):
        self.hw("key", self.app.proc.pid, 30, "cmd")    # Cmd+]

    def reload(self):
        self.hw("key", self.app.proc.pid, 15, "cmd")

    def new_tab(self, url):
        self.hw("key", self.app.proc.pid, 17, "cmd")
        time.sleep(0.8)
        self.type_address(url)

    def next_tab(self):
        self.hw("key", self.app.proc.pid, 48, "ctrl")

    def wait_page(self, c, name, secs=12):
        end = time.time() + secs
        while time.time() < end:
            if self.now_shows(c) == name:
                time.sleep(0.6)
                return True
            time.sleep(0.2)
        return False

    def watch(self, c, step, do, want, typed=False, settle=1.0, limit=12.0, needs=None):
        """Capture while `do()` runs and until page `want` (a name, or several) has been up for `settle` s (or `limit` s passed)."""
        want = (want,) if isinstance(want, str) else want
        shots_dir = self.out / ("%s-%s" % (c, step))
        shutil.rmtree(shots_dir, ignore_errors=True)
        cam = Camera(self.window["id"], shots_dir)
        time.sleep(0.4)
        self.t_input = time.time()
        do()
        from PIL import Image
        seen_at, end, k = None, time.time() + limit, 0
        while time.time() < end and (seen_at is None or time.time() - seen_at < settle):
            time.sleep(0.05)
            with cam.lock:
                last = max(cam.shots)[1] if cam.shots else None
            if last is not None and seen_at is None and which_page(driver.open_srgb(last).convert("RGB"))[0] in want:
                seen_at = time.time()
        shots = cam.stop()
        # Only pictures that differ from the one before are read again.
        rows, prev, todo = [], None, []
        for t, p in shots:
            img = Image.open(p).convert("RGB")
            key = img.tobytes()
            if key != prev:
                todo.append(p)
                prev = key
                page, share = which_page(driver.open_srgb(p).convert("RGB"))
            rows.append({"t": t, "file": p.name, "same_as": todo[-1].name, "page": page})
        # Only the strip with the address bar is read, enlarged: a small line beside a caret or a border was missed
        # in a third of the pictures. The same strip is read once.
        words, strips = {}, {}
        for p in todo:
            strip = Image.open(p).convert("RGB")
            strip = strip.crop((0, 0, strip.width, int(strip.width * 0.105)))
            key = strip.tobytes()
            if key not in strips:
                strips[key] = p.with_name("bar-" + p.name)
                strip.resize((strip.width * 3, strip.height * 3), Image.LANCZOS).save(strips[key])
            words[p.name] = strips[key].name
        bars, files = {}, sorted(set(strips.values()))
        for i in range(0, len(files), 40):
            r = subprocess.run([str(self.ocr), *map(str, files[i:i + 40])], capture_output=True, text=True)
            for line in r.stdout.splitlines():
                d = json.loads(line)
                bars[pathlib.Path(d["file"]).name] = [dict(w, h=w["h"] / 3) for w in d["words"]]
        words = {k: bars.get(v, []) for k, v in words.items()}
        for f in files:
            f.unlink()
        for r in rows:
            r["addr"] = address_in(words.get(r["same_as"], []))
        # While an address is being typed the bar holds half an address: judged from Return on.
        out = judge([r for r in rows if r["t"] >= self.t_input] if typed else rows, typed,
                    LIMIT_MS if self.is_chrome else limit_for("%s/%s" % (c, step), self.chrome_ms))
        skipped = len([r for r in rows if r["t"] < self.t_input]) if typed else 0
        if "first" in out:
            out["first"] += skipped
        out["old_gone_ms"] = max([round((b - self.t_input) * 1000) for _, b, _ in
                                  spans(rows, lambda r: r["page"] == rows[0]["page"])] or [0]) if rows and rows[0]["page"] not in want else 0
        out["new_page_ms"] = next((round((r["t"] - self.t_input) * 1000) for r in rows
                                   if r["page"] in want and r["t"] >= self.t_input), None)
        # Which addresses the bar showed after the input, and until when.
        out["addresses"] = {a: round((max(r["t"] for r in rows if r["addr"] == a) - self.t_input) * 1000)
                            for a in {r["addr"] for r in rows if r["addr"] and r["t"] >= self.t_input}}
        keep = {rows[out["first"]]["file"]} if "first" in out else set()
        if out["ok"] is None or out["new_page_ms"] is None:     # what stood there instead
            keep |= {r["file"] for r in rows[len(rows) // 2:len(rows) // 2 + 1] + rows[-1:]}
        for t, p in shots:
            if p.name not in keep:
                p.unlink()
        out["pictures_kept"] = sorted(str(shots_dir / k) for k in keep)
        t0 = self.t_input
        out["timeline"] = self.timeline(rows, t0)
        name = "%s: the picture is the page the address bar names" % step
        why = needs() if needs else ""
        if why:
            out.update(ok=None, says="not set up: " + why)
        if out["ok"] is None:
            self.not_run(c, name, out["says"])
        else:
            self.expect(c, name, out["ok"], "%s; %s" % (out["says"] or "longest mismatch %d ms" % out["mismatch_ms"],
                                                        " ".join(out["timeline"])))
        self.expect(c, "%s: the new page came" % step, out["new_page_ms"] is not None, "after %s ms" % out["new_page_ms"])
        self.table["%s/%s" % (c, step)] = {k: v for k, v in out.items()}
        return out

    @staticmethod
    def timeline(rows, t0):
        """["+0 ALPHA@alpha", "+140 ALPHA@bravo", ...]: picture@address, each change once."""
        out, last = [], None
        for r in rows:
            now = "%s@%s" % (r["page"].upper(), r["addr"] or "?")
            if now != last:
                out.append("%+d %s" % ((r["t"] - t0) * 1000, now))
                last = now
        return out

    # ── cases ───────────────────────────────────────────────────────────────
    def link_case(self, c, how="", busy=0, host="127.0.0.1", **q):
        u = self.pages.url
        to = "http://127.0.0.1:%d/bravo.html" % closed_port() if q.get("fail") == "refused" else u("bravo", host=host, **q)
        if self.open_url(c, u("alpha", to=to, how=how, **({"busy": busy} if busy else {}))):
            # A page that fails or is empty: an error page, a blank one or what came of it, but never the old page.
            odd = q.get("empty") or q.get("fail")
            out = self.watch(c, "go", self.click_page, ("blank", "bravo") if odd else "bravo")
            if odd:     # what stands there in the end, in words, and whether Back leaves it
                self.capture(c, "end")
                r = subprocess.run([str(self.ocr), str(self.out / (c + ".end.png"))], capture_output=True, text=True)
                out["end_words"] = [w["t"] for w in json.loads(r.stdout.splitlines()[0])["words"]][:30]
                self.watch(c, "back", self.back, "alpha")

    def heard(self, path, since):
        return [at for at, what in list(self.pages.log) if what == path and at >= since]

    def hang(self, kind, how, limit=20.0):
        """An old page proven stuck, then left. (A link has to be handled by the stuck page itself: slow in any browser.)"""
        c, u = "hang_%s_%s" % (kind, how), self.pages.url
        next_ = u("bravo", host="localhost" if how.endswith("_site") else "127.0.0.1")
        how = how.removesuffix("_site")
        keys, how = how.endswith("_keys"), how.removesuffix("_keys")
        old = u("alpha", hang=kind, **({"to": next_} if how == "link" else {}))
        if not self.open_url(c, old if how in ("typed", "link") else next_):
            return
        if how in ("tab", "back"):
            self.new_tab(old) if how == "tab" else self.type_address(old)
            if not self.expect(c, "the old page is on screen", self.wait_page(c, "alpha")):
                return
        if how == "back" and not keys and not self.expect(c, "the Back button is found", self.find_back()):
            return
        t0 = time.time()
        self.click_page()
        end = time.time() + 4
        while time.time() < end and not self.heard("/started", t0):
            time.sleep(0.02)
        while time.time() < end and (time.time() - t0 < 0.5 or self.heard("/tick", time.time() - 0.3)):
            time.sleep(0.02)    # stuck: 300 ms without a tick
        do = {"typed": lambda: self.type_address(next_, mouse=not keys), "back": self.back if keys else self.back_button, "tab": self.next_tab, "link": self.click_page}[how]

        def needs():
            ticks = [at for at in self.heard("/tick", self.t_input - 0.25) if at <= self.t_input]
            return "" if self.heard("/started", t0) and not ticks else "the old page was not stuck when the user acted"
        out = self.watch(c, "go", do, "bravo", typed=how == "typed", limit=limit, needs=needs)
        out["stuck_until_ms"] = next((round((at - self.t_input) * 1000) for at in self.heard("/tick", self.t_input)), None)

    def refused(self):
        """The next page's server refuses the connection."""
        self.link_case("refused", fail="refused")

    def error_empty(self):
        """The next page is a 500 with no body."""
        self.link_case("error_empty", fail="error")

    def cut_off(self):
        """The connection closes inside the next page's body."""
        self.link_case("cut_off", fail="cut")

    def busy_long(self):
        """A link on a page whose script works in slices of 3 s."""
        self.link_case("busy_long", busy=3000, wait=300)

    def slow_css_cross(self):
        """The same stylesheet on a page of another origin."""
        self.link_case("slow_css_cross", host="localhost", css=2000)

    def slow_css_long(self):
        """A stylesheet that takes 9 s: how long the old picture is held at most."""
        self.link_case("slow_css_long", css=9000)

    def slow_css_long_cross(self):
        """The same to another origin."""
        self.link_case("slow_css_long_cross", host="localhost", css=9000)

    def empty_cross(self):
        """An empty page of another origin."""
        self.link_case("empty_cross", host="localhost", empty=1)

    def empty(self):
        """The next page has an empty body: the old page must still go."""
        self.link_case("empty", empty=1)

    def link(self):
        """A link to a page the server answers after 1.5 s."""
        self.link_case("link", wait=1500)

    def link_cross(self):
        """The same to another origin (localhost)."""
        self.link_case("link_cross", host="localhost", wait=1500)

    def location(self):
        """The page itself sets location to a page the server answers after 3 s."""
        self.link_case("location", how="location", wait=3000)

    def half_body(self):
        """The server sends the headers and a third of the page, then stalls 3 s."""
        self.link_case("half_body", stall=3000)

    def slow_css(self):
        """The new page answers at once; its stylesheet takes 2 s."""
        self.link_case("slow_css", css=2000)

    def busy_link(self):
        """A link on a page whose script never rests (200 ms of every 220)."""
        self.link_case("busy_link", busy=200, wait=500)

    def typed(self):
        """An address typed over a page, answered after 1.5 s."""
        c, u = "typed", self.pages.url
        if self.open_url(c, u("alpha")):
            self.watch(c, "go", lambda: self.type_address(u("bravo", wait=1500)), "bravo", typed=True)

    def history(self):
        """Back, forward and reload between two pages the server answers after 0.8 s."""
        c, u = "history", self.pages.url
        if not self.open_url(c, u("alpha", wait=800, to=u("bravo", wait=800))):
            return
        self.click_page()
        self.expect(c, "the second page is on screen", self.wait_page(c, "bravo"))
        self.watch(c, "back", self.back, "alpha")
        self.watch(c, "forward", self.forward, "bravo")
        self.watch(c, "reload", self.reload, "bravo", settle=1.5)

    def typed_back(self):
        """An address that never answers is typed, then Back is pressed: the typed address goes, the page before comes."""
        c, u = "typed_back", self.pages.url
        if not self.open_url(c, u("bravo")):
            return
        self.type_address(u("alpha"))
        if not self.expect(c, "the second page is on screen", self.wait_page(c, "alpha")):
            return
        self.type_address(u("gamma", wait=30000))
        time.sleep(1.0)
        self.watch(c, "back", self.back, "bravo", typed=True)

    def tabs(self):
        """A new tab typed to a page answered after 1.5 s, then three switches between the two."""
        c, u = "tabs", self.pages.url
        if not self.open_url(c, u("alpha")):
            return
        self.watch(c, "new", lambda: self.new_tab(u("gamma", wait=1500)), "gamma", typed=True)
        for i, want in enumerate(("alpha", "gamma", "alpha")):
            self.watch(c, "switch%d" % i, self.next_tab, want)

    def opened(self):
        """window.open to a page the server answers after 2 s."""
        self.link_case("opened", how="open", wait=2000)

    # ── leaving a heavy recorded page while it still loads ──────────────────
    NEXT = "http://bravo.test/bravo.html"

    def leave_har(self, work):
        """The recording plus our own next page, and a link to it laid over the recorded page. The next page turns
        GAMMA when it is pressed: that is when it can be used."""
        import gzip
        with gzip.open(self.har_gz, "rt", encoding="utf-8") as f:
            har = json.load(f)
        entries = har["log"]["entries"]
        doc = next(e for e in entries if e["response"]["status"] == 200
                   and "html" in (e["response"].get("content", {}).get("mimeType") or ""))
        self.heavy = doc["request"]["url"]
        doc["response"]["headers"] = [h for h in doc["response"]["headers"]
                                      if not h["name"].lower().startswith("content-security-policy")]
        link = ("<a href='%s' style='position:fixed;left:0;top:200px;width:420px;height:300px;z-index:2147483647;"
                "background:#fff;color:#000;font:bold 40px Arial'>LEAVE HERE</a>" % self.NEXT)
        text = doc["response"]["content"]["text"]
        if doc["response"]["content"].get("encoding") == "base64":
            import base64
            text = base64.b64decode(text).decode("utf-8", "replace")
            doc["response"]["content"].pop("encoding")
        doc["response"]["content"]["text"] = re.sub(r"(<body\b[^>]*>)", lambda m: m.group(1) + link, text, count=1)
        body = page_html("bravo", {}).replace("</body>", "<script>document.addEventListener('mousedown',function(){"
                "document.body.style.background='rgb(%d,%d,%d)';document.getElementById('a').textContent='GAMMA'})</script></body>"
                % PAGES["gamma"])
        entries.append({"startedDateTime": doc["startedDateTime"], "time": 50,
                        "request": {"method": "GET", "url": self.NEXT, "headers": [], "queryString": []},
                        "response": {"status": 200, "statusText": "OK", "headers": [{"name": "Content-Type", "value": "text/html"}],
                                     "content": {"mimeType": "text/html", "text": body, "size": len(body)}}})
        path = work / "leave.har"
        path.write_text(json.dumps(har))
        return path

    def leave(self, how):
        """One way of leaving; the times from the input to the last picture of the old page, to the next page and to its
        first answer to a press."""
        c = "leave_" + how
        from PIL import Image
        work = self.out / c
        shutil.rmtree(work, ignore_errors=True)
        work.mkdir(parents=True)
        har = self.leave_har(work)
        srv = subprocess.Popen([sys.executable, str(HERE.parent / "replay/server.py"), str(har), "--port", "0",
                                "--time-scale", "1", "--miss-log", str(work / "misses.txt")],
                               stdout=subprocess.PIPE, stderr=open(work / "server.log", "w"), text=True, cwd=str(HERE.parent / "replay"))
        try:
            m = re.search(r"(http://127\.0\.0\.1:\d+)", srv.stdout.readline())
            if not self.expect(c, "the recording is served", bool(m)):      # never without it: the page would load live
                return
            env = {"PROXY": m.group(1)} if self.is_chrome else {"HIWAVE_REPLAY_PROXY": m.group(1)}
            if not self.open_url(c, self.NEXT, env):
                return
            start = {"tab": lambda: self.new_tab(self.heavy)}.get(how, lambda: self.type_address(self.heavy))
            start()
            end = time.time() + 20
            while time.time() < end and self.scene(self.capture(c, "now")[0]) != "old":
                time.sleep(0.05)
            time.sleep(1.0)     # it shows something and is still loading
            cam = Camera(self.window["id"], work / "shots")
            time.sleep(0.3)
            t0 = time.time()
            if how == "typed":
                self.type_address(self.NEXT)
                t0 = self.t_input
            else:
                w = self.window
                {"link": lambda: self.hw("click", self.app.proc.pid, int((0 if self.is_chrome else 220) + 200), 480),
                 "back": self.back, "tab": self.next_tab}[how]()
            end, presses = time.time() + 40, 0
            while time.time() < end:
                with cam.lock:
                    last = max(cam.shots)[1] if cam.shots else None
                now = self.scene(driver.open_srgb(last)) if last else ""
                if now == "gamma":
                    break
                if now == "bravo":
                    self.click_page()
                    presses += 1
                time.sleep(0.05)
            rows = [(t, self.scene(driver.open_srgb(p)), p) for t, p in cam.stop()]
            after = [r for r in rows if r[0] >= t0]
            ms = lambda want: next((round((t - t0) * 1000) for t, s, _ in after if s in want), None)  # noqa: E731
            olds = [t for t, s, _ in after if s == "old"]
            res = {"old_gone_ms": round((max(olds) - t0) * 1000) if olds else 0, "next_page_ms": ms(("bravo", "gamma")),
                   "usable_ms": ms(("gamma",)), "presses": presses, "pictures": len(rows)}
            self.table[c] = dict(res, ok=res["usable_ms"] is not None, mismatch_ms=0, blank_ms=0, new_page_ms=res["next_page_ms"],
                                 longest_gap_ms=0, says=json.dumps(res))
            self.expect(c, "the next page came and answered a press", res["usable_ms"] is not None, json.dumps(res))
            for _, _, p in rows:
                p.unlink()
        finally:
            srv.terminate()
            srv.wait(10)
            har.unlink(missing_ok=True)

    @staticmethod
    def scene(img):
        """bravo / gamma by colour, else "old" when much is drawn, else "blank"."""
        import pictures
        img = img.convert("RGB")
        page = which_page(img)[0]
        body = img.crop((img.width // 4, img.height // 5, img.width, img.height))
        return page if page in ("bravo", "gamma") else ("blank" if pictures.flat_share(body) > 0.9 else "old")

    def leave_link(self):
        """Leave a recorded news page by a link while it is still loading."""
        self.leave("link")

    def leave_typed(self):
        """Leave it by the address bar."""
        self.leave("typed")

    def leave_back(self):
        """Leave it by Back."""
        self.leave("back")

    def leave_tab(self):
        """Leave it by switching to the first tab."""
        self.leave("tab")

    LEAVE = ["leave_link", "leave_typed", "leave_back", "leave_tab"]
    CASES = ["link", "link_cross", "location", "half_body", "slow_css", "slow_css_cross", "slow_css_long",
             "slow_css_long_cross", "empty", "empty_cross", "refused", "error_empty", "cut_off", "busy_link", "busy_long",
             *HANG_CASES,
             "typed", "typed_back", "history", "tabs", "opened"]


for _k in HANGS:
    for _h in HANG_WAYS:
        setattr(Agree, "hang_%s_%s" % (_k, _h), hang_check(_k, _h))


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--app", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--cases", default=",".join(Agree.CASES))
    ap.add_argument("--har", help="a recording (.har.gz) of a heavy page: enables %s" % ", ".join(Agree.LEAVE))
    ap.add_argument("--hwdrive")
    a = ap.parse_args()
    names = [n for n in a.cases.split(",") if n]
    if [n for n in names if n not in Agree.CASES + (Agree.LEAVE if a.har else [])]:
        ap.error("cases are %s; with --har also %s" % (", ".join(Agree.CASES), ", ".join(Agree.LEAVE)))
    driver.install_stop_signals()
    d = Agree(a)
    d.har_gz = pathlib.Path(a.har).expanduser() if a.har else None
    try:
        rc = d.run(names)
    finally:
        driver.ignore_stop_signals()
        d.close_page()
    (d.out / "agree.json").write_text(json.dumps(d.table, indent=1))
    for k, v in d.table.items():
        print("%-18s ok=%-5s mismatch %5d ms  old page gone %s ms  blank %5d ms  new page %s ms  (%d pictures, longest gap %d ms)  bar until %s  %s" % (
            k, v["ok"], v["mismatch_ms"], v["old_gone_ms"], v["blank_ms"], v["new_page_ms"], v["pictures"], v["longest_gap_ms"], v.get("addresses"), v["says"]))
    return rc


if __name__ == "__main__":
    sys.exit(main())
