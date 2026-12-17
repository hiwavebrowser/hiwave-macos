#!/usr/bin/env python3
"""Served-content diff: does a site serve HiWave differently, or does our engine render it wrong?

    served_diff.py --capture-bin PARITY_CAPTURE [--site ID ...] [--out DIR] [--md FILE]

Report-only (UNKNOWN-BROWSER arm, the owner approved 2026-12-15); nothing here feeds a gate verdict.

Four loads per site, from the real-site board's list (websuite/realsite-top20.json), in this order:
chrome (a), hiwave, chrome-as-hiwave, chrome (b).

  hiwave            parity-capture --url (the board's flags), with --dump-har and --dump-frame.
  chrome            the pinned Chrome for Testing 148, headless, presenting its own headed identity
                    (HeadlessChrome/ read as Chrome/, its own client hints).
  chrome-as-hiwave  the same Chrome presenting HiWave's exact User-Agent and Sec-CH-UA client hints
                    (and navigator.userAgentData), through CDP (tools/served_diff/chrome_served.mjs).

The identities are not typed in here: before the sites, a loopback probe page is loaded by the
capture binary and by each Chrome profile; the server records the headers each sent and the page
reports navigator.userAgent / userAgentData. chrome-as-hiwave's profile is built from what the
binary reported, and the run stops if its headers then differ from the binary's (instrument broken).

Per arm, from its HAR: the top-level document's status and final URL through HTTP redirects, its
HTML bytes, the script URLs the served HTML names (served signal) and the scripts fetched with their
bytes (report-only: our engine decides what it fetches), challenge / unsupported-browser / consent
page detection, and the count of 403 and 429 answers.

Verdict per site:
  SAME-SERVED          hiwave was served what chrome was, and the first viewports agree (pixel diff
                       <= the board's LOOKS RIGHT bound, or Chrome's own self-diff when larger).
  ENGINE               served the same, but our frame differs (or our capture failed).
  SERVED-DIFFERENTLY   hiwave and chrome were served differently, and chrome-as-hiwave was served
                       what hiwave was: the site keys on the identity (UA sniffing).
  SERVED-OTHER         served differently, but chrome-as-hiwave got chrome's page: not the identity
                       (transport, TLS, header shape, or requests our engine makes).
  UNCLEAR              served differently, chrome-as-hiwave matches neither.
  NO-ORACLE            no Chrome load gave a document, or Chrome itself was blocked.
  NO-CAPTURE           the hiwave capture recorded no document.
"Served the same" allows each signal its noise: chrome (a) vs chrome (b) sets it.

Outputs stay in --out (HARs, frames; keep them on the measuring machine). The markdown table carries
statuses, byte counts and verdicts only, no page content and no URL queries.
"""

import argparse
import base64
import http.server
import json
import os
import re
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "scripts"))
import realsite_board  # noqa: E402  (run_json, pixel_diff, LOOKS_RIGHT_MAX, the pinned Chrome)

CHROME_SERVED = Path(__file__).resolve().parent / "chrome_served.mjs"
SITES_FILE = REPO / "websuite" / "realsite-top20.json"
ARMS = ("chrome-a", "hiwave", "chrome-as-hiwave", "chrome-b")
SETTLE_MS = realsite_board.CHROME_SETTLE_MS
LOAD_TIMEOUT_MS = realsite_board.LOAD_TIMEOUT_MS
# Identity headers compared between the binary and chrome-as-hiwave (the profile's contract).
IDENTITY_HEADERS = ("user-agent", "sec-ch-ua", "sec-ch-ua-mobile", "sec-ch-ua-platform")
# Other request headers shown side by side in the report (a finding, not a check).
SHOWN_HEADERS = IDENTITY_HEADERS + ("accept", "accept-language", "accept-encoding")
HEV_KEYS = ["architecture", "bitness", "brands", "fullVersionList", "mobile", "model", "platform",
            "platformVersion", "uaFullVersion", "wow64", "formFactors"]

# ---------------------------------------------------------------------------------------------------
# Identity probe

PROBE_PAGE = ("""<!doctype html><html><head><title>identity probe</title><script>
function send(d){var x=new XMLHttpRequest();x.open('GET','/report?d='+encodeURIComponent(JSON.stringify(d)),false);x.send();}
var u=navigator.userAgentData;
var r={ua:navigator.userAgent,vendor:navigator.vendor,secure:window.isSecureContext,uad:u?u.toJSON():null};
send(r);
if(u){u.getHighEntropyValues(%s).then(function(h){r.hev=h;send(r);});}
</script></head><body>identity probe</body></html>""" % json.dumps(HEV_KEYS)).encode()


class _ProbeServer:
    """A loopback server (a potentially trustworthy origin: client hints are sent) that records the
    document request's headers and the page's last report."""

    def __init__(self):
        self.doc_headers = None
        self.report = None
        probe = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                if self.path.startswith("/report"):
                    q = urllib.parse.parse_qs(urllib.parse.urlparse(self.path).query)
                    try:
                        probe.report = json.loads(q["d"][0])
                    except (KeyError, ValueError):
                        pass
                    body, ctype = b"ok", "text/plain"
                else:
                    if probe.doc_headers is None:
                        probe.doc_headers = {k.lower(): v for k, v in self.headers.items()}
                    body, ctype = PROBE_PAGE, "text/html"
                self.send_response(200)
                self.send_header("content-type", ctype)
                self.send_header("content-length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *a):
                pass

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.url = "http://127.0.0.1:%d/probe" % self.server.server_address[1]

    def __enter__(self):
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        return self

    def __exit__(self, *exc):
        self.server.shutdown()
        self.server.server_close()


def identity_of(doc_headers, report):
    """What one arm presented: the document request's headers we show, and the page's report."""
    return {"sent": {k: v for k, v in (doc_headers or {}).items() if k in SHOWN_HEADERS},
            "page": report}


def probe_capture(capture_bin):
    with _ProbeServer() as p:
        subprocess.run([str(capture_bin), "--url", p.url, "--timeout-ms", "20000"],
                       capture_output=True, text=True, timeout=60)
        return identity_of(p.doc_headers, p.report)


def probe_chrome(profile, env, workdir):
    with _ProbeServer() as p:
        chrome_load(p.url, None, None, profile, env, workdir, settle_ms=1500)
        return identity_of(p.doc_headers, p.report)


def chrome_profile(user_agent, hev):
    """The CDP override for a UA and its getHighEntropyValues: metadata always goes with the UA,
    else Chrome drops its client hints."""
    hev = hev or {}
    return {"userAgent": user_agent, "userAgentMetadata": {
        "brands": hev.get("brands") or [],
        "fullVersionList": hev.get("fullVersionList") or [],
        # Deprecated in CDP but still what Chrome answers for uaFullVersion; unset, Chrome fills its own.
        "fullVersion": hev.get("uaFullVersion") or "",
        "platform": hev.get("platform") or "",
        "platformVersion": hev.get("platformVersion") or "",
        "architecture": hev.get("architecture") or "",
        "model": hev.get("model") or "",
        "mobile": bool(hev.get("mobile")),
        "bitness": hev.get("bitness") or "",
        "wow64": bool(hev.get("wow64")),
    }}


def headed_ua(ua):
    """What the same Chrome sends headed (realsite_launch.mjs oracleUserAgent)."""
    return str(ua).replace("HeadlessChrome/", "Chrome/")


def identity_mismatch(a, b):
    """The identity headers on which two probes disagree: [(name, a's, b's)]."""
    return [(h, a["sent"].get(h), b["sent"].get(h)) for h in IDENTITY_HEADERS
            if a["sent"].get(h) != b["sent"].get(h)]


# ---------------------------------------------------------------------------------------------------
# Loads

def chrome_load(url, har, png, profile, env, workdir, settle_ms=SETTLE_MS):
    prof = "-"
    if profile is not None:
        fd, prof = tempfile.mkstemp(suffix=".json", dir=workdir)
        with os.fdopen(fd, "w") as f:
            json.dump(profile, f)
    try:
        res, err, _ = realsite_board.run_json(
            ["node", str(CHROME_SERVED), "load", url, str(har or "-"), str(png or "-"), prof, str(settle_ms)],
            timeout=120, env=env)
    finally:
        if prof != "-":
            os.unlink(prof)
    return res if res is not None else {"status": "error", "error": err}


def hiwave_load(capture_bin, url, har, frame):
    res, err, code = realsite_board.run_json(
        [str(capture_bin), "--url", url, "--width", "1280", "--height", "800",
         "--timeout-ms", str(LOAD_TIMEOUT_MS), "--dump-frame", str(frame), "--dump-har", str(har),
         "--follow-script-navigation", str(realsite_board.FOLLOW_SCRIPT_NAV)],
        timeout=LOAD_TIMEOUT_MS // 1000 + 15)
    return res if res is not None else {"status": "crash", "error": err, "exit_code": code}


# ---------------------------------------------------------------------------------------------------
# HAR summary

def _mime(e):
    return str(((e.get("response") or {}).get("content") or {}).get("mimeType") or "").lower()


def _body(e):
    """The decoded body as bytes, or None when the HAR did not keep it."""
    c = (e.get("response") or {}).get("content") or {}
    text = c.get("text")
    if text is None:
        return None
    if c.get("encoding") == "base64":
        try:
            return base64.b64decode(text)
        except ValueError:
            return None
    return text.encode("utf-8", errors="replace")


def _header(e, name):
    for h in (e.get("response") or {}).get("headers") or []:
        if str(h.get("name") or "").lower() == name:
            return str(h.get("value") or "")
    return None


def url_shape(url):
    """scheme://host/path: no query or fragment (they can carry tokens and vary per load)."""
    p = urllib.parse.urlsplit(url or "")
    return "%s://%s%s" % (p.scheme, p.netloc, p.path or "/") if p.netloc else (url or "")


def redirect_chain(entries):
    """The first request through its HTTP redirects: the list of entries, last = the answer."""
    if not entries:
        return []
    chain = [entries[0]]
    while len(chain) <= 20:
        at = chain[-1]
        status = (at.get("response") or {}).get("status") or 0
        if not 300 <= status < 400:
            break
        target = (at.get("response") or {}).get("redirectURL") or _header(at, "location")
        if not target:
            break
        target = urllib.parse.urljoin((at.get("request") or {}).get("url") or "", target)
        start = entries.index(at) + 1
        nxt = next((e for e in entries[start:] if (e.get("request") or {}).get("url") == target), None)
        if nxt is None:
            break
        chain.append(nxt)
    return chain


SCRIPT_SRC = re.compile(r"<script\b[^>]*?\bsrc\s*=\s*[\"']?([^\"'\s>]+)", re.I)
INLINE_SCRIPT = re.compile(r"<script\b(?![^>]*\bsrc\s*=)[^>]*>", re.I)
TITLE = re.compile(r"<title[^>]*>(.*?)</title>", re.I | re.S)

# Pages that are a gate in front of the site, not the site. Searched in the top-level document.
CHALLENGE = [
    ("cloudflare", re.compile(r"/cdn-cgi/challenge-platform|cf-chl-|<title>\s*Just a moment|Attention Required! \| Cloudflare", re.I)),
    ("datadome", re.compile(r"captcha-delivery\.com", re.I)),
    ("perimeterx", re.compile(r"px-captcha|_pxCaptcha|perimeterx\.net/.*captcha", re.I)),
    ("aws-waf", re.compile(r"awswaf|aws-waf-token|challenge\.js\?.*awswaf", re.I)),
    ("akamai", re.compile(r"<title>\s*Access Denied\s*</title>.*Reference\s*&#32;#|sec-if-cpt|/_sec/cp_challenge", re.I | re.S)),
]
GENERIC_CAPTCHA = re.compile(r"g-recaptcha|h-captcha|hcaptcha\.com/1/api|turnstile", re.I)
UNSUPPORTED = re.compile(r"(?:browser (?:is )?(?:not|no longer) supported|unsupported browser|"
                         r"(?:upgrade|update) your browser|switch to a supported browser)", re.I)
CONSENT_HOSTS = re.compile(r"^(?:consent\.(?:google|youtube|yahoo)\.[a-z.]+|guce\.yahoo\.com|"
                           r"consent\.[a-z0-9-]+\.[a-z.]+)$", re.I)
SMALL_DOC = 50_000


def gate_kind(status, answer, body_text, final_url):
    """'challenge:<vendor>' / 'unsupported' / 'consent' / None for a top-level answer."""
    if answer is not None and _header(answer, "cf-mitigated"):
        return "challenge:cloudflare"
    if answer is not None and _header(answer, "x-amzn-waf-action"):
        return "challenge:aws-waf"
    for vendor, pat in CHALLENGE:
        if pat.search(body_text):
            return "challenge:" + vendor
    small = len(body_text) < SMALL_DOC
    if (status >= 400 or small) and GENERIC_CAPTCHA.search(body_text):
        return "challenge:captcha"
    if small and UNSUPPORTED.search(body_text):
        return "unsupported"
    host = urllib.parse.urlsplit(final_url or "").hostname or ""
    if CONSENT_HOSTS.match(host):
        return "consent"
    return None


def is_script(e):
    m = _mime(e)
    if "javascript" in m or "ecmascript" in m:
        return True
    path = urllib.parse.urlsplit((e.get("request") or {}).get("url") or "").path
    return not m and path.endswith((".js", ".mjs"))


def summarize_har(har):
    """What one arm was served, from its HAR (see the module docstring)."""
    entries = ((har or {}).get("log") or {}).get("entries") or []
    out = {"entries": len(entries),
           "denied_403": sum(1 for e in entries if (e.get("response") or {}).get("status") == 403),
           "throttled_429": sum(1 for e in entries if (e.get("response") or {}).get("status") == 429)}
    chain = redirect_chain(entries)
    if not chain:
        out["document"] = False
        return out
    answer = chain[-1]
    status = (answer.get("response") or {}).get("status") or 0
    final = (answer.get("request") or {}).get("url") or ""
    body = _body(answer)
    text = body.decode("utf-8", errors="replace") if body is not None else ""
    title = TITLE.search(text)
    scripts = [e for e in entries if is_script(e)]
    out.update({
        "document": True,
        "status": status,
        "redirects": [(e.get("response") or {}).get("status") for e in chain[:-1]],
        "final_url": url_shape(final),
        "html_bytes": len(body) if body is not None else None,
        "title_len": len(title.group(1).strip()) if title else 0,
        "doc_scripts": sorted({url_shape(urllib.parse.urljoin(final, s)) for s in SCRIPT_SRC.findall(text)}),
        "inline_scripts": len(INLINE_SCRIPT.findall(text)),
        "fetched_scripts": len({url_shape((e.get("request") or {}).get("url")) for e in scripts}),
        "script_bytes": sum(len(_body(e) or b"") or int(((e.get("response") or {}).get("content") or {}).get("size") or 0)
                            for e in scripts),
        "gate": gate_kind(status, answer, text, final),
    })
    return out


def load_har(path):
    try:
        return json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None


# ---------------------------------------------------------------------------------------------------
# Comparison and verdict

def rel(a, b):
    if a is None or b is None:
        return None
    return abs(a - b) / max(a, b, 1)


def jaccard(a, b):
    a, b = set(a or ()), set(b or ())
    return 1.0 if not a and not b else len(a & b) / len(a | b)


def noise_of(ca, cb):
    """Tolerances from chrome (a) vs chrome (b): the same browser, the same minute."""
    noise = {"html_tol": 0.25, "script_jmin": 0.6}
    if ca and cb and ca.get("document") and cb.get("document"):
        r = rel(ca.get("html_bytes"), cb.get("html_bytes"))
        if r is not None:
            noise["html_tol"] = max(0.25, 2 * r)
        noise["script_jmin"] = min(0.6, jaccard(ca["doc_scripts"], cb["doc_scripts"]) - 0.2)
    return noise


def served_differences(a, b, noise):
    """How two arms' served documents differ beyond noise: a list of short reasons ([] = same)."""
    if not a.get("document") or not b.get("document"):
        return ["document missing"] if a.get("document") != b.get("document") else []
    why = []
    if a["status"] != b["status"]:
        why.append("status %s vs %s" % (a["status"], b["status"]))
    if a["final_url"] != b["final_url"]:
        why.append("final URL differs")
    if a["gate"] != b["gate"]:
        why.append("gate %s vs %s" % (a["gate"] or "none", b["gate"] or "none"))
    r = rel(a["html_bytes"], b["html_bytes"])
    if r is not None and r > noise["html_tol"]:
        why.append("html %s vs %s B" % (a["html_bytes"], b["html_bytes"]))
    j = jaccard(a["doc_scripts"], b["doc_scripts"])
    if j < noise["script_jmin"]:
        why.append("doc scripts J=%.2f" % j)
    return why


def verdict(s, pixel=None, chrome_noise_pct=None, looks_max=realsite_board.LOOKS_RIGHT_MAX):
    """(verdict, reasons) for one site. `s` maps arm -> HAR summary; `pixel` is hiwave vs chrome's
    first-viewport diff in percent (None: not measured / our frame missing)."""
    ca, cb, hw, ch = s.get("chrome-a"), s.get("chrome-b"), s.get("hiwave"), s.get("chrome-as-hiwave")
    chromes = [c for c in (ca, cb) if c and c.get("document")]
    if not chromes:
        return "NO-ORACLE", ["no chrome document"]
    if all(c.get("gate") and c["gate"] != "consent" for c in chromes) or all(c["status"] >= 400 for c in chromes):
        return "NO-ORACLE", ["chrome itself was %s" % (chromes[0].get("gate") or "HTTP %d" % chromes[0]["status"])]
    if not hw or not hw.get("document"):
        return "NO-CAPTURE", ["hiwave HAR has no document"]
    ref = chromes[0]
    noise = noise_of(ca, cb)
    hw_vs_c = served_differences(hw, ref, noise)
    if not hw_vs_c:
        bound = max(looks_max, chrome_noise_pct or 0)
        if pixel is None:
            return "ENGINE", ["served the same; no hiwave frame"]
        if pixel > bound:
            return "ENGINE", ["served the same; pixel %.1f%% > %.0f%%" % (pixel, bound)]
        return "SAME-SERVED", []
    if not ch or not ch.get("document"):
        return "UNCLEAR", hw_vs_c + ["chrome-as-hiwave has no document"]
    ch_vs_hw = served_differences(ch, hw, noise)
    ch_vs_c = served_differences(ch, ref, noise)
    if not ch_vs_hw:
        return "SERVED-DIFFERENTLY", hw_vs_c
    if not ch_vs_c:
        return "SERVED-OTHER", hw_vs_c
    return "UNCLEAR", hw_vs_c + ["chrome-as-hiwave vs hiwave: " + "; ".join(ch_vs_hw)]


# ---------------------------------------------------------------------------------------------------
# Report

def _cell(sm):
    if not sm:
        return "-"
    if not sm.get("document"):
        return "no doc"
    gate = (" " + sm["gate"]) if sm.get("gate") else ""
    return "%s%s %sK %ds" % (sm["status"], gate, round((sm["html_bytes"] or 0) / 1024), len(sm["doc_scripts"]))


def markdown_table(rows):
    lines = ["| site | verdict | chrome | hiwave | chrome-as-hiwave | 403/429 c/h/ch | fetched scripts c/h/ch (KB) | pixel h-c (c-c) | why |",
             "|---|---|---|---|---|---|---|---|---|"]
    for r in rows:
        s = r["arms"]
        c, h, ch = s.get("chrome-a"), s.get("hiwave"), s.get("chrome-as-hiwave")
        blocks = "/".join("%d+%d" % (x.get("denied_403", 0), x.get("throttled_429", 0)) if x else "-" for x in (c, h, ch))
        fetched = "/".join("%d (%d)" % (x.get("fetched_scripts", 0), x.get("script_bytes", 0) // 1024)
                           if x and x.get("document") else "-" for x in (c, h, ch))
        pix = "%s (%s)" % tuple("-" if v is None else "%.1f%%" % v for v in (r.get("pixel"), r.get("chrome_noise")))
        lines.append("| %s | %s | %s | %s | %s | %s | %s | %s | %s |" % (
            r["id"], r["verdict"], _cell(c), _cell(h), _cell(ch), blocks, fetched, pix, "; ".join(r["why"]) or ""))
    return "\n".join(lines)


def identity_table(ids):
    names = list(ids)
    lines = ["| header / value | " + " | ".join(names) + " |", "|---|" + "---|" * len(names)]
    for h in SHOWN_HEADERS:
        lines.append("| `%s` | %s |" % (h, " | ".join("`%s`" % ids[n]["sent"].get(h, "(not sent)") for n in names)))
    for key, get in (("navigator.userAgentData.brands", lambda p: (p.get("uad") or {}).get("brands")),
                     ("getHighEntropyValues", lambda p: p.get("hev"))):
        lines.append("| %s | %s |" % (key, " | ".join(
            "`%s`" % json.dumps(get(ids[n]["page"] or {}), separators=(",", ":")) for n in names)))
    return "\n".join(lines)


# ---------------------------------------------------------------------------------------------------

def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--capture-bin", required=True, type=Path)
    ap.add_argument("--site", action="append", default=[])
    ap.add_argument("--out", type=Path, default=REPO / "scratch" / ("served-diff-" + time.strftime("%Y%m%d-%H%M%S")))
    ap.add_argument("--md", type=Path, help="also write the markdown tables here")
    a = ap.parse_args(argv)
    env = dict(os.environ)
    if not env.get("PARITY_CHROME_PATH") and realsite_board.DEFAULT_CHROME.exists():
        env["PARITY_CHROME_PATH"] = str(realsite_board.DEFAULT_CHROME)
    a.out.mkdir(parents=True, exist_ok=True)

    hw_id = probe_capture(a.capture_bin)
    if not hw_id["page"] or not hw_id["page"].get("hev"):
        print("INSTRUMENT: the capture binary's probe gave no userAgentData report: %s" % hw_id)
        return 2
    own = probe_chrome(None, env, a.out)
    if not own["page"]:
        print("INSTRUMENT: chrome probe gave no report")
        return 2
    profiles = {
        "chrome": chrome_profile(headed_ua(own["page"]["ua"]), own["page"].get("hev")),
        "chrome-as-hiwave": chrome_profile(hw_id["page"]["ua"], hw_id["page"]["hev"]),
    }
    ids = {"hiwave": hw_id, "chrome": probe_chrome(profiles["chrome"], env, a.out),
           "chrome-as-hiwave": probe_chrome(profiles["chrome-as-hiwave"], env, a.out)}
    bad = identity_mismatch(ids["hiwave"], ids["chrome-as-hiwave"])
    if bad:
        print("INSTRUMENT: chrome-as-hiwave does not present HiWave's identity: %s" % bad)
        return 2
    (a.out / "identities.json").write_text(json.dumps(ids, indent=1))
    print(identity_table(ids), flush=True)

    sites = json.loads(SITES_FILE.read_text())["sites"]
    if a.site:
        sites = [s for s in sites if s["id"] in a.site]
    rows = []
    for site in sites:
        sid, url = site["id"], site["url"]
        d = a.out / sid
        d.mkdir(exist_ok=True)
        loads = {}
        for arm in ARMS:
            har = d / ("%s.har" % arm)
            if arm == "hiwave":
                loads[arm] = hiwave_load(a.capture_bin, url, har, d / "hiwave.ppm")
            else:
                prof = profiles["chrome-as-hiwave" if arm == "chrome-as-hiwave" else "chrome"]
                loads[arm] = chrome_load(url, har, d / ("%s.png" % arm), prof, env, a.out)
        arms = {arm: summarize_har(load_har(d / ("%s.har" % arm))) for arm in ARMS}
        pixel = noise = None
        if (d / "hiwave.ppm").exists() and (d / "chrome-a.png").exists():
            pixel = realsite_board.pixel_diff(d / "chrome-a.png", d / "hiwave.ppm", None, env).get("diffPercent")
        if (d / "chrome-b.png").exists() and (d / "chrome-a.png").exists():
            noise = realsite_board.pixel_diff(d / "chrome-a.png", d / "chrome-b.png", None, env).get("diffPercent")
        v, why = verdict(arms, pixel, noise)
        row = {"id": sid, "verdict": v, "why": why, "arms": arms, "pixel": pixel, "chrome_noise": noise,
               "loads": {k: {x: loads[k].get(x) for x in ("status", "http_status", "final_url", "nav_error", "error")}
                         for k in loads}}
        (d / "served.json").write_text(json.dumps(row, indent=1, default=str))
        rows.append(row)
        print("%-12s %-18s %s" % (sid, v, "; ".join(why)), flush=True)
    table = markdown_table(rows)
    (a.out / "summary.json").write_text(json.dumps(rows, indent=1, default=str))
    print(table)
    if a.md:
        a.md.write_text("## Identities\n\n%s\n\n## Sites\n\n%s\n" % (identity_table(ids), table))
    return 0


if __name__ == "__main__":
    sys.exit(main())
