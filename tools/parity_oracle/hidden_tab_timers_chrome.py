#!/usr/bin/env python3
"""VIEW-PER-TAB VT2: what Chrome 148 does to a page whose tab is hidden behind another one.

Playwright cannot measure this: it keeps every page it drives visible (headless or headed, a tab
behind another or a minimised window: a Playwright probe read `visible` throughout on 2026-12-21,
#2128). So this
drives a plain Chrome for Testing: tab A opens, tab B is opened in front of it by a second
launch, and A is brought back through the DevTools HTTP endpoint (`/json/activate`; AppleScript
waits on an Automation prompt). Nothing is emulated: no DevTools session is attached to the page. A's page counts a 10 ms interval, a setTimeout(0)
chain, rAF, a MessageChannel chain and a postMessage chain per second, logs visibilitychange against the window's focus and blur, and posts
its record here once it has been shown again for 2 s. Once silent, once playing a WebAudio tone, and once with A's window covered by another app's
window instead of a tab.

It opens real windows: run it only under the real-window lock (the serial queue), with the
machine idle. It kills only the Chrome it started.

Usage: hidden_tab_timers_chrome.py --chrome <Chrome for Testing 148.0.7778.216 binary> [--hide-s 15]
"""
import argparse
import http.server
import socket
import urllib.request
import json
import shutil
import subprocess
import sys
import tempfile
import threading
import time

PAGE = """<!doctype html><title>%(name)s</title><body style="background:%(bg)s"><script>
const t0 = performance.now(), now = () => Math.round(performance.now() - t0);
const rec = { vis: [], order: [], interval: [], chain: [], raf: [], mc: {}, pm: {} };
const bump = (o) => { const b = Math.floor(now() / 100); o[b] = (o[b] || 0) + 1; };
document.addEventListener('visibilitychange', () => {
  rec.vis.push([now(), document.visibilityState]);
  rec.order.push([now(), 'visibilitychange:' + document.visibilityState]);
  if (document.visibilityState === 'visible' && rec.vis.some((v) => v[1] === 'hidden'))
    setTimeout(() => fetch('/rec', { method: 'POST', body: JSON.stringify(rec) }), 2000);
});
['focus', 'blur'].forEach((t) => addEventListener(t, (e) => { if (e.target === window) rec.order.push([now(), t]); }));
// A focused field: whether it hears focus/blur with its tab (#2126), and keeps the focus.
const f = document.createElement('input'); document.body.appendChild(f);
['focus', 'blur', 'focusin', 'focusout'].forEach((t) => f.addEventListener(t, () =>
  rec.order.push([now(), t + ':field:' + (document.activeElement === f)])));
f.focus();
if (%(main)s) {
  setInterval(() => rec.interval.push(now()), 10);
  (function chain() { rec.chain.push(now()); setTimeout(chain, 0); })();
  (function frame() { rec.raf.push(now()); requestAnimationFrame(frame); })();
  // Message tasks: a MessageChannel chain (React's scheduler) and a window.postMessage chain.
  const ch = new MessageChannel();
  ch.port1.onmessage = () => { bump(rec.mc); ch.port2.postMessage(0); };
  ch.port2.postMessage(0);
  addEventListener('message', (e) => { if (e.data === 'pm') { bump(rec.pm); postMessage('pm', '*'); } });
  postMessage('pm', '*');
  if (location.search.includes('tone')) {
    const ac = new AudioContext(), osc = ac.createOscillator(), gain = ac.createGain();
    gain.gain.value = 0.02; osc.connect(gain).connect(ac.destination); osc.start();
    rec.tone = ac.state;
  }
}
</script>"""

RECORDS = []


class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_GET(self):
        main = self.path.startswith("/a")
        body = (PAGE % {"name": "A" if main else "B", "bg": "#f00" if main else "#00f",
                        "main": "true" if main else "false"}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        n = int(self.headers.get("Content-Length") or 0)
        RECORDS.append(json.loads(self.rfile.read(n)))
        self.send_response(204)
        self.end_headers()


# Keeps Chrome off the macOS keychain, whose prompt only the owner can clear (scripts/chrome.sh).
KEYCHAIN_OFF = ["--use-mock-keychain", "--password-store=basic"]

def per_second(times, start, end):
    """Callbacks in each whole second of [start, end)."""
    out = []
    t = start
    while t + 1000 <= end:
        out.append(sum(1 for x in times if t <= x < t + 1000))
        t += 1000
    return out


def summarise(rec):
    hide = next((v[0] for v in rec["vis"] if v[1] == "hidden"), None)
    show = next((v[0] for v in rec["vis"] if v[1] == "visible"), None)
    out = {"tone": rec.get("tone"), "order": rec["order"], "hidden_ms": None}
    if hide is None or show is None:
        out["error"] = "no hide/show seen: %s" % rec["vis"]
        return out
    out["hidden_ms"] = show - hide
    for k in ("interval", "chain", "raf"):
        out[k] = {"shown_before_per_s": per_second(rec[k], max(0, hide - 2000), hide),
                  "hidden_per_s": per_second(rec[k], hide, show),
                  "shown_after_per_s": per_second(rec[k], show, show + 2000),
                  "first_after_show_ms": next((x - show for x in rec[k] if x >= show), None)}
    for k in ("mc", "pm"):
        # Counted in 100 ms buckets in the page (a message chain runs too often to log each run).
        buckets = {int(b): n for b, n in rec[k].items()}

        def per_s(start, end):
            out_s, t = [], start
            while t + 1000 <= end:
                out_s.append(sum(n for b, n in buckets.items() if t <= b * 100 < t + 1000))
                t += 1000
            return out_s
        out[k] = {"shown_before_per_s": per_s(max(0, hide - 2000), hide), "hidden_per_s": per_s(hide, show),
                  "shown_after_per_s": per_s(show, show + 2000)}
    return out


def run_covered(chrome, port, hide_s):
    """Tab A's window covered by another app's window (a second Chrome with its own profile) for
    `hide_s`, then uncovered: whether Chrome counts an occluded window as hidden."""
    RECORDS.clear()
    profiles = [tempfile.mkdtemp(prefix="hidden-tab-oracle-"), tempfile.mkdtemp(prefix="hidden-tab-cover-")]
    base = "http://127.0.0.1:%d" % port
    common = ["--no-first-run", "--no-default-browser-check", "--disable-features=Translate", *KEYCHAIN_OFF]
    a = subprocess.Popen([chrome, "--user-data-dir=" + profiles[0], "--window-position=200,200",
                          "--window-size=800,600"] + common + [base + "/a?covered"],
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    cover = None
    try:
        time.sleep(5)
        cover = subprocess.Popen([chrome, "--user-data-dir=" + profiles[1], "--window-position=0,0",
                                  "--window-size=1400,1100"] + common + [base + "/b"],
                                 stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        time.sleep(hide_s)
        cover.terminate()
        cover.wait(10)
        cover = None
        end = time.time() + 10
        while not RECORDS and time.time() < end:
            time.sleep(0.2)
        if RECORDS:
            return summarise(RECORDS[0])
        return {"error": "A posted nothing: Chrome never reported the covered window hidden"}
    finally:
        for proc in (cover, a):
            if proc is None:
                continue
            proc.terminate()
            try:
                proc.wait(10)
            except subprocess.TimeoutExpired:
                proc.kill()
        for profile in profiles:
            shutil.rmtree(profile, ignore_errors=True)


def run(chrome, port, hide_s, tone):
    RECORDS.clear()
    profile = tempfile.mkdtemp(prefix="hidden-tab-oracle-")
    base = "http://127.0.0.1:%d" % port
    sock = socket.socket()
    sock.bind(("127.0.0.1", 0))
    devtools = sock.getsockname()[1]
    sock.close()
    args = [chrome, "--user-data-dir=" + profile, "--remote-debugging-port=%d" % devtools, "--no-first-run", "--no-default-browser-check",
            "--autoplay-policy=no-user-gesture-required", "--disable-features=Translate", *KEYCHAIN_OFF]
    a = subprocess.Popen(args + [base + "/a" + ("?tone" if tone else "")], stdout=subprocess.DEVNULL,
                         stderr=subprocess.DEVNULL)
    try:
        time.sleep(5)
        # A second launch on the same profile opens B as a tab in front of A.
        subprocess.run(args + [base + "/b"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=30)
        time.sleep(hide_s)
        tabs = json.load(urllib.request.urlopen("http://127.0.0.1:%d/json/list" % devtools, timeout=10))
        tab_a = next(t["id"] for t in tabs if t.get("type") == "page" and t.get("url", "").startswith(base + "/a"))
        urllib.request.urlopen("http://127.0.0.1:%d/json/activate/%s" % (devtools, tab_a), timeout=10).read()
        end = time.time() + 10
        while not RECORDS and time.time() < end:
            time.sleep(0.2)
        return summarise(RECORDS[0]) if RECORDS else {"error": "A posted nothing"}
    finally:
        a.terminate()
        try:
            a.wait(10)
        except subprocess.TimeoutExpired:
            a.kill()
        shutil.rmtree(profile, ignore_errors=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--chrome", required=True)
    ap.add_argument("--hide-s", type=float, default=15)
    a = ap.parse_args()
    version = subprocess.run([a.chrome, "--version"], capture_output=True, text=True).stdout.strip()
    if "148.0.7778.216" not in version:
        print("expected Chrome for Testing 148.0.7778.216, got %r" % version, file=sys.stderr)
        return 2
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    port = server.server_address[1]
    out = {"chrome": version, "hide_s": a.hide_s, "silent": run(a.chrome, port, a.hide_s, False),
           "audible": run(a.chrome, port, a.hide_s, True), "covered": run_covered(a.chrome, port, a.hide_s)}
    print(json.dumps(out, indent=1))
    server.shutdown()
    return 0


if __name__ == "__main__":
    sys.exit(main())
