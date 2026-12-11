#!/usr/bin/env python3
"""IN-SITE-NAV-SWEEP: can a user go to pages within the first site?

For each board site (websuite/realsite-top25.json), headless, with parity-capture:

1. Discover: load the home page, from the newest board archive's HAR through the loopback replay
   server (tools/replay/server.py), or live when the archive has no HAR for the site, and list up
   to --hops same-site links that a click at their centre hits, nav/menu links first, then article
   and heading links, then the rest, in document order. A home whose own script navigates (a JS
   interstitial that submits a form on DOMContentLoaded, `location.replace`, a meta refresh) is
   followed up to --redirects times, as the app follows it (parity-capture
   --follow-script-navigation), and links are discovered on the page it lands on. When the archive's
   HAR does not hold where the script went (replay answers a miss 404), the home is loaded live
   instead and marked `home_source: live (script nav)`.
2. Click: for each link, load the home page again and click its centre for real (the engine's
   mouse down/up/click at the point, not `location`), then turn the live loop (--click-live-ms)
   for what the click's handlers start. Recorded: whether the click event reached the link, whether
   a listener called preventDefault(), the link the click follows (`ClickOutcome::navigate`), a
   navigation the page's script asked for (`navigation_requested`), and a same-document URL change
   (pushState) with its text change.
3. Load: a hop whose click started a navigation loads the target LIVE in a fresh capture (no HAR
   holds the pages a click leads to; cookies from the home load are not carried), and records the
   final URL and status, whether a document committed, text characters and box count (non-blank),
   console errors, and `load_ms` (request to document laid out: the headless stand-in for time to
   first paint). A target whose script redirects (`location`, meta refresh) is followed up to
   --redirects times, as the app follows it.
4. Chrome: for each hop that did not reach a page, tools/nav_sweep/chrome_clicks.mjs clicks the
   same link in Chromium on Chrome's own HAR of the home load (--chrome-all: every hop). A hop
   where Chrome does not navigate either (a menu button, a dialog opener) is `same-as-chrome`,
   not a failure.

Each hop gets one class:
  ok                    navigation started, a non-blank document committed
  spa-ok                the page changed route in the same document (pushState) and its text changed
  same-as-chrome        did not navigate (or was refused) and Chrome did the same
  click-did-nothing     the click event did not reach the link (another element was hit) or reached
                        it, was not cancelled, and no navigation started
  script-no-navigation  a listener cancelled the click (or handled it) and nothing navigated
  blocked-or-refused    the target answered >= 400, or the load was refused or failed
  loaded-blank          the target committed but shows (almost) nothing
  crash-or-hang         a capture timed out or exited without a result
  harness-error         the click run itself failed (the home did not load again, a followed hop
                        failed): the click never ran, so it says nothing about RustKit's click
  not-run-live-cap      the click run was not made: the site's live-load cap was reached
plus `home-failed` for a site whose home page did not load and `no-links` when discovery found none.

Measurement only. Writes OUT/results.json and OUT/report.md (a site x hop table and the failure
classes with counts and examples). URLs in both lose their query and fragment (they can carry
session ids and tokens). OUT is local-only: it holds each site's console logs and, while the
site runs, a copy of its archived HAR (recorded cookies; removed when the site is done), and
OUT/.gitignore keeps all of it out of git wherever --out points. Every capture waits until the 1-minute load average is at or
under --max-load (default 14).

Live traffic is rate-limited by the tool, whatever the run: live page loads to one host are at
least --live-gap-s apart (default 2 s), and a site gets at most --live-cap live page loads per run
(default 6), counted in total:
  - each live RustKit capture is one, plus one for each script navigation it followed (from the
    capture's `script_navigations`; the page's own redirect chain, followed back to back as a
    browser does, so not gapped);
  - each Chrome-side hop is one for the page its click leads to (never in a HAR), plus one for
    its home load when there is no Chrome HAR; chrome_clicks.mjs spaces its hops by the same gap
    in both modes, waits the full gap between a live home load and its click, and starts its
    first hop a full gap after RustKit's last live load to the host.
Past the cap, a click run is `not-run-live-cap`, a hop target is not loaded and Chrome clicks no
more hops (`chrome_live_capped`). Replay (HAR) loads are not limited. Both settings are in the
report header.

  python3 tools/nav_sweep/sweep.py --bin target/release/parity-capture --out /tmp/nav-sweep
"""
import argparse
import gzip
import json
import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from urllib.parse import urlsplit

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "scripts"))
from realsite_har import main_document  # noqa: E402

INPUTS = Path.home() / "Library" / "Application Support" / "hiwave" / "realsite-inputs"
CLASSES = ["ok", "spa-ok", "same-as-chrome", "click-did-nothing", "script-no-navigation", "blocked-or-refused",
           "loaded-blank", "crash-or-hang", "harness-error", "not-run-live-cap"]
BLANK_TEXT, BLANK_BOXES = 50, 10

# Same site: the last two host labels (three under a two-letter second-level label: co.uk).
SITE_JS = r"""
function __site(h) { var p = h.toLowerCase().split('.'); var n = (p.length > 2 && p[p.length - 2].length <= 3 && p[p.length - 1].length == 2) ? 3 : 2; return p.slice(-n).join('.'); }
"""

DISCOVER_JS = SITE_JS + r"""
(function () {
  var here = __site(location.hostname), vw = innerWidth, vh = innerHeight, seen = {}, out = [];
  var links = document.querySelectorAll('a[href]');
  for (var i = 0; i < links.length; i++) {
    var a = links[i], u;
    try { u = new URL(a.getAttribute('href'), location.href); } catch (e) { continue; }
    if (u.protocol !== 'http:' && u.protocol !== 'https:') continue;
    if (__site(u.hostname) !== here) continue;
    var key = u.origin + u.pathname + u.search;
    if (key === location.origin + location.pathname + location.search) continue;
    if (seen[key]) continue;
    var r = a.getBoundingClientRect();
    if (!(r.width > 2 && r.height > 2)) continue;
    var x = r.left + Math.min(r.width / 2, 40), y = r.top + r.height / 2;
    if (x < 1 || y < 1 || x >= vw - 1 || y >= vh - 1) continue;
    var hit = document.elementFromPoint(x, y);
    if (!hit || !(hit === a || a.contains(hit))) continue;
    var score = a.closest('nav,header,[role=navigation],[role=menu],[role=menubar],menu') ? 3
      : (a.closest('article,main,h1,h2,h3,[role=main]') ? 2 : 1);
    seen[key] = 1;
    out.push({ href: u.href, x: Math.round(x * 10) / 10, y: Math.round(y * 10) / 10, score: score, order: i,
               text: (a.textContent || a.getAttribute('aria-label') || '').replace(/\s+/g, ' ').trim().slice(0, 40) });
  }
  out.sort(function (p, q) { return q.score - p.score || p.order - q.order; });
  return JSON.stringify({ total: links.length, candidates: out.slice(0, 40) });
})()
"""

ARM_JS = r"""
(function () {
  var s = window.__navSweep = { reached: false, target: null, prevented: null,
    href: location.href, history: history.length, text: (document.body ? document.body.innerText || '' : '').length };
  window.addEventListener('click', function (e) {
    var a = e.target && e.target.closest ? e.target.closest('a[href]') : null;
    s.reached = true; s.target = a ? a.href : (e.target && e.target.tagName) || null;
  }, true);
  window.addEventListener('click', function (e) { s.prevented = e.defaultPrevented; }, false);
  return 'armed';
})()
"""

READ_JS = r"""
(function () {
  var s = window.__navSweep || {};
  return JSON.stringify({ reached: !!s.reached, target: s.target, prevented: s.prevented,
    hrefBefore: s.href, hrefAfter: location.href, historyDelta: history.length - (s.history || 0),
    textBefore: s.text, textAfter: (document.body ? document.body.innerText || '' : '').length });
})()
"""

STATS_JS = r"""
(function () {
  var text = (document.body ? document.body.innerText || '' : '').replace(/\s+/g, ' ').trim().length, boxes = 0;
  var all = document.body ? document.body.getElementsByTagName('*') : [];
  for (var i = 0; i < all.length && boxes < 100000; i++) { var r = all[i].getBoundingClientRect(); if (r.width > 0 && r.height > 0) boxes++; }
  return JSON.stringify({ text: text, boxes: boxes, title: document.title.slice(0, 80), href: location.href });
})()
"""


class LiveBudget:
    """Honest, low-volume live traffic: at least `gap_s` between live loads to one host, and at most
    `cap` live loads per site per run (`new_site` starts the next site's count)."""

    def __init__(self, gap_s=2.0, cap=6, clock=time.monotonic, sleep=time.sleep):
        self.gap_s, self.cap, self.clock, self.sleep = gap_s, cap, clock, sleep
        self.last, self.used, self.skipped = {}, 0, 0

    def new_site(self):
        self.used, self.skipped = 0, 0

    def reserve(self, n):
        """Up to `n` units of what the cap leaves, without waiting (a caller that paces its own
        loads, the Chrome script); returns how many were granted."""
        got = max(0, min(n, self.cap - self.used))
        self.used += got
        self.skipped += n - got
        return got

    def wait_gap(self, url):
        """Wait out the host's gap since its last live load, without counting a load."""
        host = urlsplit(url).hostname or ""
        if host in self.last:
            wait = self.last[host] + self.gap_s - self.clock()
            if wait > 0:
                self.sleep(wait)

    def mark(self, url):
        """Record a live load to `url`'s host made by someone else (the Chrome script)."""
        self.last[urlsplit(url).hostname or ""] = self.clock()

    def take(self, url):
        """Whether a live load of `url` may go ahead; waits out the host's gap first."""
        if self.used >= self.cap:
            self.skipped += 1
            return False
        host = urlsplit(url).hostname or ""
        if host in self.last:
            wait = self.last[host] + self.gap_s - self.clock()
            if wait > 0:
                self.sleep(wait)
        self.last[host] = self.clock()
        self.used += 1
        return True


LIVE = LiveBudget()


def wait_for_load(max_load):
    waited = 0
    while os.getloadavg()[0] > max_load:
        time.sleep(5)
        waited += 5
    return waited


def ascii_js(js):
    """Wrap a snippet that returns a string so the string is ASCII: execute_script returns the
    value in Rust's debug form, which writes some code points as `\\u{..}` (not JSON)."""
    # The snippet runs through an indirect eval of its own source: it may be several statements
    # (a function declaration, then the expression whose value is wanted).
    return ("(function(){var s=(0,eval)(%s);return typeof s==='string'?s.replace(/[\\u007f-\\uffff]/g,"
            "function(c){return '\\\\u'+('000'+c.charCodeAt(0).toString(16)).slice(-4);}):s;})()" % json.dumps(js))


def js_value(raw):
    """execute_script's debug form (`String("...")`) to the string the script returned."""
    if raw is None:
        return None
    m = re.fullmatch(r'String\((".*")\)', raw.strip(), re.S)
    return json.loads(m.group(1)) if m else raw


# A URL's query and fragment, wherever the URL sits in a string (a field that is a URL, or one
# quoted in an error message or a console line): cut at the first `?` or `#` after the scheme.
URL_TAIL_RE = re.compile(r"""([a-zA-Z][a-zA-Z0-9+.-]*://[^\s?#"'<>()]*)[?#][^\s"'<>()]*""")


def without_query(value):
    """A copy of a results record with every URL's query and fragment dropped, in URL fields and
    in text that quotes URLs (R2 6296971239, 6297402096)."""
    if isinstance(value, dict):
        return {k: without_query(v) for k, v in value.items()}
    if isinstance(value, list):
        return [without_query(v) for v in value]
    if isinstance(value, str):
        return URL_TAIL_RE.sub(r"\1", value)
    return value


def write_results(out, inputs, results):
    """OUT/results.json with URLs cut to origin and path (R2 6296971239), and OUT/.gitignore so
    nothing in the local-only out directory is committed if --out lands in a checkout."""
    (out / ".gitignore").write_text("*\n")
    (out / "results.json").write_text(json.dumps({"inputs": str(inputs), "results": without_query(results)}, indent=1))


def write_report(out, results, args):
    """OUT/report.md, built from the cut results (it is the file that gets shared)."""
    text = report(without_query(results), args)
    (out / "report.md").write_text(text)
    return text


def shown_path(path):
    """A path for the shared report: relative to the repo when inside it, else its file name."""
    p = Path(path).resolve()
    try:
        return str(p.relative_to(REPO))
    except ValueError:
        return p.name


def short(url):
    p = urlsplit(url or "")
    return (p.netloc + p.path)[:70] if p.netloc else (url or "")[:70]


class Replay:
    """The loopback replay server for one site's HAR, kept for the site's home loads."""

    def __init__(self, har_gz, workdir):
        self.har = Path(workdir) / "site.har"
        with gzip.open(har_gz, "rt", encoding="utf-8") as src:
            text = src.read()
        self.har.write_text(text, encoding="utf-8")
        doc = main_document(json.loads(text))
        self.home = doc[0] if doc else None
        self.misses = Path(workdir) / "misses.txt"
        self.log = open(Path(workdir) / "server.log", "w")
        server = REPO / "tools" / "replay" / "server.py"
        self.proc = subprocess.Popen(
            [sys.executable, str(server), str(self.har), "--port", "0", "--time-scale", "0",
             "--miss-log", str(self.misses), "--no-tls"],
            stdout=subprocess.PIPE, stderr=self.log, text=True, cwd=str(server.parent))
        line = self.proc.stdout.readline().strip()
        m = re.search(r"(http://127\.0\.0\.1:\d+)", line)
        self.proxy = m.group(1) if m else None

    def miss_count(self):
        return len([l for l in self.misses.read_text().splitlines() if l.strip()]) if self.misses.exists() else 0

    def close(self):
        self.proc.terminate()
        try:
            self.proc.wait(5)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait(5)
        self.proc.stdout.close()
        self.log.close()
        # The HAR copy holds the recorded cookies: it does not outlive the site (as chrome.har).
        self.har.unlink(missing_ok=True)


def capture(args, url, actions, workdir, tag, proxy=None, timeout_ms=None, extra=()):
    """One parity-capture run; returns (result dict, console errors list)."""
    timeout_ms = timeout_ms or args.timeout_ms
    if not proxy and not LIVE.take(url):
        return {"status": "skipped", "error": "live-load cap (%d per site) reached" % LIVE.cap}, []
    wait_for_load(args.max_load)
    console = Path(workdir) / ("%s.console.jsonl" % tag)
    acts = Path(workdir) / ("%s.actions.json" % tag)
    acts.write_text(json.dumps(actions), encoding="utf-8")
    cmd = [args.bin, "--url", url, "--width", "1280", "--height", "800", "--timeout-ms", str(timeout_ms),
           "--actions", str(acts), "--console-log", str(console),
           # Whole URLs: a hop's target is loaded next. write_results cuts them for the output.
           "--nav-keep-query"]
    if proxy:
        cmd += ["--replay-proxy", proxy]
    cmd += list(extra)
    started = time.time()
    try:
        p = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout_ms / 1000 + 30)
        lines = [l for l in p.stdout.splitlines() if l.strip().startswith("{")]
        res = json.loads(lines[-1]) if lines else {"status": "crash", "error": "exit %s: %s" % (p.returncode, p.stderr[-300:])}
    except subprocess.TimeoutExpired:
        res = {"status": "timeout", "error": "no result after %.0f s" % (time.time() - started)}
    res["wall_s"] = round(time.time() - started, 1)
    if not proxy:
        # Each followed script navigation was a live page load of its own (R2 6283648005).
        LIVE.used += len(res.get("script_navigations") or [])
        # The gap runs from the end of the load, not from when it was granted (R1 6283951241).
        LIVE.mark(url)
    errors = []
    if console.exists():
        for line in console.read_text(errors="replace").splitlines():
            try:
                rec = json.loads(line)
            except ValueError:
                continue
            # console_file.rs: `kind` console / uncaught / unhandled_rejection, `level`, `message`.
            if str(rec.get("level", "")).lower() == "error" or rec.get("kind") in ("uncaught", "unhandled_rejection"):
                errors.append(str(rec.get("message") or "")[:160])
    return res, errors


def follow_flags(args):
    """parity-capture flags that follow the home page's own script navigations, as the app does."""
    return ["--follow-script-navigation", str(args.redirects)] if args.redirects > 0 else []


def replay_lacks_script_nav(res):
    """Whether a home capture on the archive's HAR followed a script navigation the HAR does not
    hold: a followed hop the replay server answered with an error (it answers a miss 404), or a hop
    whose load failed outright."""
    if res.get("status") != "ok":
        return "script navigation" in str(res.get("error") or "")
    return any((hop.get("status") or 0) >= 400 for hop in res.get("script_navigations") or [])


def load_home(args, site, replay, inputs_dir, work):
    """Load the home page for discovery, following its script navigations: on the archive's HAR
    when there is one, else (or when the HAR lacks where the script went) live. Returns
    (home url, proxy, home_source, result, console errors)."""
    flags, discover = follow_flags(args), [{"type": "eval", "text": ascii_js(DISCOVER_JS)}]
    if replay:
        home = replay.home or site["url"]
        res, errors = capture(args, home, discover, work, "home", replay.proxy, extra=flags)
        if not replay_lacks_script_nav(res):
            return home, replay.proxy, "har:%s" % inputs_dir.name, res, errors
        res, errors = capture(args, site["url"], discover, work, "home-live", extra=flags)
        return site["url"], None, "live (script nav)", res, errors
    res, errors = capture(args, site["url"], discover, work, "home", extra=flags)
    return site["url"], None, "live", res, errors


def load_target(args, url, work, tag):
    """Load a hop's target live, following up to --redirects script redirects (a `location`
    set by the page's script or a meta refresh), as the app follows them."""
    chain, load_ms, errors = [], 0.0, []
    for k in range(args.redirects + 1):
        lres, lerrors = capture(args, url, [{"type": "eval", "text": ascii_js(STATS_JS)}], work, "%s%s" % (tag, "-r%d" % k if k else ""))
        load_ms += lres.get("load_ms") or 0
        errors += lerrors
        stats = json.loads(step_value(lres, 0) or "{}") if lres.get("status") == "ok" else {}
        nxt = (lres.get("navigation_requested") or {}).get("url") if lres.get("status") == "ok" else None
        chain.append(url)
        if not nxt or k == args.redirects:
            break
        url = nxt
    # load_ms_total: the sum over the script-redirect chain's captures (not time to first paint
    # of one document); stats and status are the last capture's.
    return {"status": lres.get("status"), "error": (lres.get("error") or "")[:200] or None,
            "source": "live", "load_ms_total": round(load_ms, 1), "stats": stats, "final_url": stats.get("href") or url,
            "script_redirects": chain[1:], "console_errors": len(errors), "console_error_sample": errors[:3],
            "wall_s": lres.get("wall_s")}


def chrome_side(args, rec, inputs_dir, work):
    """Chrome clicking the same links (chrome_clicks.mjs), on Chrome's own HAR of the home load."""
    hops = [h for h in rec["hops"] if h["class"] not in ("ok", "spa-ok", "harness-error", "not-run-live-cap")] \
        if not args.chrome_all else rec["hops"]
    src = inputs_dir / rec["site"] / "chrome.har.gz" if inputs_dir else None
    # Each hop's click target loads live (a HAR never holds it), and so does its home without a
    # HAR: only as many hops as the cap leaves. chrome_clicks.mjs paces them by the gap itself.
    per_hop = 1 if (src and src.exists()) else 2
    want = per_hop * len(hops)
    granted = LIVE.reserve(want)
    fits = granted // per_hop
    LIVE.used -= granted - fits * per_hop  # a half-granted hop's unit goes back
    rec["chrome_live_capped"] = len(hops) - fits
    hops = hops[:fits]
    if not hops:
        return
    har = None
    if src and src.exists():
        har = work / "chrome.har"
        with gzip.open(src, "rt", encoding="utf-8") as f:
            har.write_text(f.read(), encoding="utf-8")
    spec = {"home": rec["home"], "har": str(har) if har else None, "width": 1280, "height": 800,
            "gap_ms": int(LIVE.gap_s * 1000),
            "hops": [{"n": h["n"], "href": h["link"]["href"], "x": h["link"]["x"], "y": h["link"]["y"]} for h in hops]}
    (work / "chrome-in.json").write_text(json.dumps(spec))
    wait_for_load(args.max_load)
    # Chrome's first hop loads live from the site's host (its click target always, its home without
    # a HAR): a full gap after RustKit's last live load there. Its later hops pace themselves.
    LIVE.wait_gap(rec["home"])
    try:
        subprocess.run(["node", str(Path(__file__).with_name("chrome_clicks.mjs")), str(work / "chrome-in.json"),
                        str(work / "chrome-out.json")], capture_output=True, text=True, timeout=120 + 60 * len(hops))
        got = {h["n"]: h for h in json.loads((work / "chrome-out.json").read_text())["hops"]}
    except (subprocess.TimeoutExpired, OSError, ValueError) as e:
        got = {h["n"]: {"error": repr(e)[:200]} for h in hops}
    finally:
        # Full URLs (the hops' links, Chrome's answers): removed once read, as chrome.har is.
        for name in ("chrome-in.json", "chrome-out.json"):
            (work / name).unlink(missing_ok=True)
    LIVE.mark(rec["home"])
    for h in hops:
        h["chrome"] = got.get(h["n"])
        h["class_before_chrome"] = h["class"]
        h["class"] = vs_chrome(h)
    if har:
        har.unlink()


def vs_chrome(hop):
    """A failure Chrome shares is not RustKit's: the class becomes `same-as-chrome`."""
    c, chrome = hop["class"], hop.get("chrome") or {}
    nav = chrome.get("navigated")
    if nav is None or c in ("harness-error", "not-run-live-cap"):
        return c
    if c in ("click-did-nothing", "script-no-navigation") and nav == "none":
        return "same-as-chrome"
    if c == "blocked-or-refused" and nav == "document" and (chrome.get("status") or 0) >= 400:
        return "same-as-chrome"
    return c


def step_value(res, i):
    steps = res.get("action_results") or []
    return js_value(steps[i].get("value")) if len(steps) > i else None


def classify(hop):
    click, load = hop.get("click") or {}, hop.get("load")
    if click.get("status") in ("timeout", "crash"):
        return "crash-or-hang"
    if click.get("status") == "skipped":
        return "not-run-live-cap"
    if click.get("status") != "ok" or (click.get("read_status") or "ok") != "ok":
        # The click run failed before or around the click (the home did not load again, a followed
        # hop failed), or its final read failed so there is no probe: nothing here is about the
        # click (R2 on #1830).
        return "harness-error"
    if hop.get("target"):
        if load is None:
            return "crash-or-hang"
        if load.get("status") in ("timeout", "crash"):
            return "crash-or-hang"
        if load.get("status") == "skipped":
            return "not-run-live-cap"
        if load.get("status") != "ok":
            return "blocked-or-refused"
        stats = load.get("stats") or {}
        if stats.get("text", 0) < BLANK_TEXT and stats.get("boxes", 0) < BLANK_BOXES:
            return "loaded-blank"
        return "ok"
    probe = click.get("probe") or {}
    if probe.get("hrefAfter") and probe.get("hrefAfter") != probe.get("hrefBefore"):
        return "spa-ok" if probe.get("textAfter") != probe.get("textBefore") else "script-no-navigation"
    if probe.get("reached") and probe.get("prevented"):
        return "script-no-navigation"
    return "click-did-nothing"


def sweep_site(args, site, inputs_dir, out):
    sid, work = site["id"], out / site["id"]
    work.mkdir(parents=True, exist_ok=True)
    rec = {"site": sid, "url": site["url"], "hops": []}
    LIVE.new_site()
    har = inputs_dir / sid / "rustkit.har.gz" if inputs_dir else None
    replay = None
    try:
        if har and har.exists():
            replay = Replay(har, work)
        home, proxy, rec["home_source"], res, errors = load_home(args, site, replay, inputs_dir, work)
        if proxy is None and replay:
            replay.close()
            replay = None
        rec["home"] = home
        rec["home_script_navigations"] = res.get("script_navigations") or []
        rec["home_status"], rec["home_error"] = res.get("status"), res.get("error")
        rec["home_load_ms"], rec["home_console_errors"] = res.get("load_ms"), len(errors)
        if res.get("status") != "ok":
            rec["outcome"] = "home-failed"
            return rec
        found = json.loads(step_value(res, 0) or "{}")
        cands = found.get("candidates") or []
        rec["links_on_page"], rec["candidates"] = found.get("total"), len(cands)
        if not cands:
            rec["outcome"] = "no-links"
            return rec
        for n, link in enumerate(cands[:args.hops], 1):
            hop = {"n": n, "link": link}
            actions = [{"type": "eval", "text": ARM_JS},
                       {"type": "click", "x": link["x"], "y": link["y"]},
                       {"type": "live", "ms": args.click_live_ms},
                       {"type": "eval", "text": ascii_js(READ_JS)}]
            misses_before = replay.miss_count() if replay else 0
            # The click run loads the home page again before it clicks: it gets the home load's
            # own time on top of the capture timeout, so a slow home is not counted as a hang.
            home_ms = int(rec.get("home_load_ms") or 0)
            # It follows the home's script navigations again, so it clicks on the page discovery saw.
            cres, _ = capture(args, home, actions, work, "hop%d-click" % n, proxy,
                              args.timeout_ms + home_ms + args.click_live_ms, extra=follow_flags(args))
            steps = cres.get("action_results") or []
            probe = json.loads(step_value(cres, 3) or "{}") if cres.get("status") == "ok" else {}
            read_status = steps[3].get("status") if len(steps) > 3 else "missing"
            nav = steps[1].get("navigate") if len(steps) > 1 else None
            asked = (cres.get("navigation_requested") or {}).get("url")
            hop["click"] = {"status": cres.get("status"), "error": cres.get("error"), "probe": probe,
                            "read_status": read_status if cres.get("status") == "ok" else None,
                            "navigate": nav, "navigation_requested": asked,
                            "replay_misses": (replay.miss_count() - misses_before) if replay else None}
            hop["target"] = nav or asked
            hop["started_by"] = "link" if nav else ("script" if asked else None)
            if hop["target"]:
                hop["load"] = load_target(args, hop["target"], work, "hop%d-load" % n)
            hop["class"] = classify(hop)
            rec["hops"].append(hop)
        if args.chrome:
            chrome_side(args, rec, inputs_dir, work)
        rec["live_loads"], rec["live_skipped"] = LIVE.used, LIVE.skipped
        for hop in rec["hops"]:
            ch = hop.get("chrome") or {}
            print("  %s hop %d %-22s %-40s chrome %s" % (sid, hop["n"], hop["class"], short(hop["link"]["href"]),
                                                       ch.get("navigated", "-")), flush=True)
        return rec
    finally:
        if replay:
            replay.close()


def report(results, args):
    lines = ["# IN-SITE-NAV-SWEEP", "",
             "binary `%s`, %d hops per site, click window %d ms, home from the board archive's HAR when "
             "present (else live), hop targets loaded live. Live loads: >= %.1f s apart per host, <= %d per "
             "site." % (shown_path(args.bin), args.hops, args.click_live_ms, LIVE.gap_s, LIVE.cap), "",
             "| site | home | " + " | ".join("hop %d" % i for i in range(1, args.hops + 1)) + " |",
             "|---|---|" + "---|" * args.hops]
    counts, examples = {}, {}
    for r in results:
        cells = []
        for hop in r.get("hops", []):
            c = hop["class"]
            counts[c] = counts.get(c, 0) + 1
            examples.setdefault(c, []).append((r["site"], hop))
            extra = ""
            if hop.get("load"):
                extra = " %s" % (hop["load"].get("status") if hop["load"].get("status") != "ok" else "%d ms" % (hop["load"].get("load_ms_total") or 0))
            cells.append("%s%s" % (c, extra))
        cells += ["" for _ in range(args.hops - len(cells))]
        home = r.get("outcome") or ("%s %s" % (r.get("home_source", "").split(":")[0], "%d ms" % (r.get("home_load_ms") or 0)))
        lines.append("| %s | %s | %s |" % (r["site"], home, " | ".join(cells)))
        if r.get("outcome"):
            counts[r["outcome"]] = counts.get(r["outcome"], 0) + 1
    lines += ["", "## Outcomes", ""] + ["- %s: %d" % (c, counts[c]) for c in sorted(counts, key=lambda c: -counts[c])]
    lines += ["", "## Failure examples", ""]
    for c in CLASSES[3:]:
        for site, hop in examples.get(c, [])[:3]:
            click = hop.get("click") or {}
            lines.append("- %s: %s hop %d `%s` (%s): click %s, prevented %s, navigate %s, script nav %s%s" % (
                c, site, hop["n"], short(hop["link"]["href"]), hop["link"].get("text", "")[:30],
                "reached" if (click.get("probe") or {}).get("reached") else "not reached",
                (click.get("probe") or {}).get("prevented"), short(click.get("navigate")) or "-",
                short(click.get("navigation_requested")) or "-",
                "; load %s %s" % ((hop.get("load") or {}).get("status"), ((hop.get("load") or {}).get("error") or "")[:100]) if hop.get("load") else "")
                + "; Chrome: %s %s" % ((hop.get("chrome") or {}).get("navigated", "-"), short((hop.get("chrome") or {}).get("url"))))
    return "\n".join(lines) + "\n"


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--bin", required=True, help="parity-capture binary")
    ap.add_argument("--out", required=True)
    ap.add_argument("--sites-file", default=str(REPO / "websuite" / "realsite-top25.json"))
    ap.add_argument("--inputs", help="board archive dir (default: the newest under %s)" % INPUTS)
    ap.add_argument("--only", help="comma-separated site ids")
    ap.add_argument("--hops", type=int, default=5)
    ap.add_argument("--click-live-ms", type=int, default=1500)
    ap.add_argument("--timeout-ms", type=int, default=30000)
    ap.add_argument("--max-load", type=float, default=14.0)
    ap.add_argument("--redirects", type=int, default=3,
                    help="script navigations followed: the home's (in each capture) and a hop target's")
    ap.add_argument("--live-gap-s", type=float, default=2.0, help="minimum seconds between live loads to one host")
    ap.add_argument("--live-cap", type=int, default=6, help="maximum live page loads per site per run")
    ap.add_argument("--chrome", action=argparse.BooleanOptionalAction, default=True,
                    help="click the same links in Chromium (chrome_clicks.mjs) for the hops that failed")
    ap.add_argument("--chrome-all", action="store_true", help="... and for every hop")
    args = ap.parse_args()
    LIVE.gap_s, LIVE.cap = args.live_gap_s, args.live_cap
    sites = json.loads(Path(args.sites_file).read_text())["sites"]
    if args.only:
        keep = set(args.only.split(","))
        sites = [s for s in sites if s["id"] in keep]
    inputs = Path(args.inputs) if args.inputs else (max(INPUTS.iterdir(), key=lambda p: p.stat().st_mtime) if INPUTS.exists() else None)
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    results = []
    for site in sites:
        print("%s ..." % site["id"], flush=True)
        try:
            results.append(sweep_site(args, site, inputs, out))
        except Exception as e:  # a harness failure is recorded, not fatal to the sweep
            results.append({"site": site["id"], "outcome": "harness-error", "error": repr(e), "hops": []})
        write_results(out, inputs, results)
    print(write_report(out, results, args))


if __name__ == "__main__":
    main()
