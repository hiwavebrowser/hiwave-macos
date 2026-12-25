#!/usr/bin/env python3
"""The nightly that asks whether the browser works: 100 of the 1,000 sites (home pages, live, loaded and nothing else)
and the home-page everyday tasks on fixed recordings, offline, HiWave beside Chrome 148, in one page of results.

    nightly_sites.py poll             launchd (nightly_sites.plist): queue tonight's job in the serial queue
    nightly_sites.py run [--bin B] [--limit N] [--part K] [--no-tasks]
                                      the job. The binary is the newest tip gate's (scripts/gate/tip.py) unless --bin

LIVE SITES ARE ONLY LOADED: no click, no key, no form (the owner has approved page loads only). The tasks click and type,
so they run on the recordings in <store>/tasks-hars alone, inside a sandbox that can reach nothing but this machine
(OFFLINE); without the recordings, or if the sandbox lets a connection out, they do not run. Nothing here records.

The list is <store>/sites/web1000.csv (`rank,domain`; not in the tree). Night K takes every tenth rank, so each night
has popular and rare sites and ten nights cover the list. A site counts when Chrome loads it that night: no error page,
no HTTP error, no challenge page, a frame that is not blank. HiWave loads it on the same terms; a challenge or an HTTP
error is "blocked", not loaded, whatever the status says. A miss is tried again once. WORSE is measured, not remembered:
what HiWave misses twice is run with last night's binary too, and a first screen that lacks Chrome's words as well.
results.json says for each site whether HiWave differs from Chrome (`differs`), whether the earlier binary did better
(`new_break`) and whether the tip gate loads that site too (`in_gate`). A site or task that breaks the harness costs only itself.
The sites run with the app's settings (app_flags); the tasks still run with a capture's own (tools/everyday_tasks/run.py).
The app's script limit is real time, so a busy machine can refuse scripts that users get: a site that lost some while
PARALLEL ran is loaded once more, alone, and that load counts (settle_refused). Scripts refused there too are a loss,
named with their number; the site is scored like every other and stays in every count. The first full pass (each of the
ten parts once, both browsers on the same night) with these settings is the baseline, <state dir>/nightly/baseline-app.json;
nights before them do not count for it. The 12-04 run used another harness and site set: its rates are history, never
set beside these.
Results: <state dir>/nightly/<date>/, nightly-latest.md.
"""
from __future__ import annotations

import argparse
import concurrent.futures
import csv
import datetime
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path[:0] = [str(HERE), str(REPO / "scripts"), str(REPO / "tools/served_diff")]
import cleanup  # noqa: E402
import limits  # noqa: E402
import realsite_board as board  # noqa: E402
import served_diff  # noqa: E402
from store import Store  # noqa: E402

PARTS = 10
PARALLEL = 3
KEEP_FRAMES = False   # a trial (--limit) keeps every frame beside Chrome's, to be looked at
KEEP_NIGHTS = 14
SITES_MIN = 60        # no site starts after this; the report says how many were not reached
ALONE_MIN = 10        # the second loads of sites that lost scripts, together
TASKS_MIN = 20        # all task runs together
STALE_DAYS = 3        # an older binary is named as old in the report
GATE_WORDS = 60       # a challenge page shows little text; many whole sites carry the same vendors' scripts
GATE_TEXT = re.compile(r"verify (?:that )?you are (?:a )?human|checking your browser|are you a robot|not a robot|unusual traffic|"
                       r"enable javascript and cookies to continue|just a moment|access denied|press and hold|security check", re.I)
OFFLINE = ["/usr/bin/sandbox-exec", "-p", '(version 1)(allow default)(deny network-outbound (remote ip "*:*"))'
           '(allow network-outbound (remote ip "localhost:*"))']
JOB = """#!/bin/bash
# the nightly site and task measurement (queued by scripts/gate/nightly_sites.py)
export PATH=$HOME/.venvs/gate/bin:/opt/homebrew/bin:/opt/homebrew/opt/rustup/bin:$PATH
exec python "%s" run
"""


def state_dir() -> Path:
    return Path(os.environ.get("GATE_STATE_DIR", Path.home() / "repos/gate-state"))


def poll() -> int:
    q = Path(os.environ.get("GATE_QUEUE_DIR") or state_dir() / "queue")
    name = "nightly-sites-" + time.strftime("%Y%m%d")
    if (q / (name + ".cmd")).exists() or (q / "done" / (name + ".log")).exists():
        print("%s is queued or ran already" % name)
        return 0
    tmp = q / (name + ".cmd.tmp")
    tmp.write_text(JOB % Path(__file__).resolve())
    tmp.rename(q / (name + ".cmd"))
    print("queued %s" % name)
    return 0


def tonight(rows: list[tuple[int, str]], part: int) -> list[tuple[int, str]]:
    return [r for r in rows if r[0] % PARTS == part % PARTS]


def newest_bin(store) -> tuple[Path | None, str]:
    """(the capture binary of the newest tip run that built one, what it is). A RED run's counts: it is what develop is."""
    for n in sorted((int(p.name[5:]) for p in (store.root / "runs").glob("batch*") if p.name[5:].isdigit() and int(p.name[5:]) > 20000000), reverse=True):
        d = store.run_dir(n)
        b = d / "bins/parity-capture"
        if b.exists():
            try:
                head = json.loads((d / "tip.json").read_text())["head"][:9]
            except (OSError, ValueError, KeyError):
                head = "unknown commit"
            age = (time.time() - b.stat().st_mtime) / 86400
            return b, "develop %s, built %s%s" % (head, time.strftime("%m-%d %H:%M", time.localtime(b.stat().st_mtime)),
                                                 " (OLD: %d days)" % age if age > STALE_DAYS else "")
    return None, ""


def sha(p: Path) -> str:
    return hashlib.sha256(Path(p).read_bytes()).hexdigest()[:12]


def http_error(res: dict) -> str | None:
    """`4xx` / `5xx` when no document request of the capture was answered 2xx."""
    docs = ((res.get("event_summary") or {}).get("requests") or {}).get("document") or {}
    return None if "2xx" in docs else next((k for k in ("4xx", "5xx") if k in docs), None)


def script_error(path: Path) -> str | None:
    """The first script that threw, from a --dump-scripts file: its message, without URLs."""
    try:
        rows = json.loads(path.read_text(errors="replace"))["scripts"]
    except (OSError, ValueError, KeyError):
        return None
    first = next((r for r in rows if r.get("outcome") == "threw"), None)
    return re.sub(r"https?://\S+", "<url>", str(first.get("detail")))[:140] if first else None


def gated(har: Path, text: str) -> str | None:
    """`challenge:<vendor>` / `unsupported` when the page shown is a bot check or a refusal in front of the site, even with
    HTTP 200: a vendor's challenge in the document (served_diff.gate_kind) or its words on screen, and little else there."""
    if len(text.split()) >= GATE_WORDS:
        return None
    try:
        # Cloudflare injects its jsd script into ordinary pages too: that alone is no challenge.
        raw = har.read_text(errors="replace").replace("/cdn-cgi/challenge-platform/scripts/jsd/", "/jsd/")
        kind = served_diff.summarize_har(json.loads(raw)).get("gate")
    except (OSError, ValueError):
        kind = None
    if kind and kind != "consent":
        return kind
    return "challenge:text" if GATE_TEXT.search(text) else None


def is_crash(res: dict) -> bool:
    return res["status"] == "crash" or "panicked" in str(res.get("error") or "")


def cause(res: dict, scripts: Path, why: str | None) -> str:
    """The first thing that went wrong in a capture that did not load, from its own output."""
    if is_crash(res):
        return "CRASH: %s" % (why or "no result")[:140]
    err = re.sub(r"https?://\S+", "<url>", str(res.get("error") or ""))
    if res["status"] != "ok":
        return ("%s: %s" % (res["status"], err)).strip(": ")[:160]
    if http_error(res):
        return "blocked: the site answered HiWave with HTTP %s" % http_error(res)
    ev = res.get("event_summary") or {}
    first = script_error(scripts)
    if first:
        return "blank; first script error: " + first
    if ev.get("unsupported_apis"):
        return "blank; unsupported: " + ", ".join(sorted(ev["unsupported_apis"])[:4])
    if ev.get("failures_by_stage"):
        return "blank; requests failed: " + ", ".join("%s %d" % kv for kv in sorted(ev["failures_by_stage"].items()))
    return "blank; no error logged"


def app_flags() -> list[str]:
    """What the app does and a capture leaves out by default: its script budget with the stop at its end, and requests
    a page makes after its load. With a capture's own 5 s, microsoft.com lost 17 to 209 scripts and its header."""
    return ["--post-load-live", "--interrupt-scripts", "--script-budget-ms", str(board.app_budget_ms())]


def refused(scripts: Path) -> int:
    """How many scripts the budget stopped or never let start, from a --dump-scripts file."""
    try:
        rows = json.loads(scripts.read_text(errors="replace"))["scripts"]
    except (OSError, ValueError, KeyError):
        return 0
    return sum(r.get("outcome") == "over_budget" or "script budget" in str(r.get("detail") or "") for r in rows)


def hiwave(binary: Path, url: str, d: Path, chrome: dict) -> dict:
    """One capture as the app loads a page (shield on, 3 s of live turns, the page's own navigations followed)."""
    d.mkdir(parents=True, exist_ok=True)
    frame, dl, scripts = d / "f.ppm", d / "dl.json", d / "scripts.json"
    t0 = time.time()
    res, err, code = board.run_json(
        [str(binary), "--url", url, "--width", "1280", "--height", "800", "--timeout-ms", "40000", "--live-ms", "3000", "--shield", *app_flags(),
         "--follow-script-navigation", "3", "--event-summary", "--dump-frame", str(frame), "--dump-display-list", str(dl),
         "--dump-scripts", str(scripts), "--dump-har", str(d / "h.har")], timeout=60)
    res = res or {"status": "timeout" if "killed" in (err or "") else "crash", "error": err}
    loads, why, _ = board.rustkit_loads(res, err, frame, chrome["fraction"])
    text = board.rustkit_viewport_text(dl, 1280, 800) if res["status"] == "ok" and dl.exists() else ""
    gate = gated(d / "h.har", text) if res["status"] == "ok" else None
    loads = bool(loads and not http_error(res) and not gate)
    out = {"loads": loads, "blocked": bool(gate or http_error(res)), "status": "crash" if is_crash(res) else res["status"], "exit": code, "s": round(time.time() - t0, 1)}
    out["refused"] = refused(scripts)
    if loads and chrome["words"]:
        got = board.words(text)
        share = len(chrome["words"] & got) / len(chrome["words"])
        out["words"], out["readable"] = round(share, 2), share >= board.READABLE_MIN
    if not loads:
        out["cause"] = "blocked: " + gate if gate else cause(res, scripts, why)
    (d / "h.har").unlink(missing_ok=True)
    if not KEEP_FRAMES:
        frame.unlink(missing_ok=True)   # 3 MB a site
        dl.unlink(missing_ok=True)
    return out


def chrome_load(url: str, d: Path) -> dict:
    d.mkdir(parents=True, exist_ok=True)
    png, txt, har = d / "chrome.png", d / "chrome.json", d / "c.har"
    c = board.chrome_capture(url, png, txt, 1280, 800, None, har_path=har)
    why = board.oracle_blocked(c) or (None if c.get("status") == "ok" and png.exists() else str(c.get("error"))[:120])
    if not why and c.get("nav_error"):
        why = str(c["nav_error"])[:120]
    frac = None if why else board.oracle_fraction(png)
    if not why and (frac is None or frac < board.BLANK_MIN_FRACTION):
        why = "blank in Chrome"
    text = "" if why else json.loads(txt.read_text(errors="replace"))["text"]
    why = why or gated(har, text)
    har.unlink(missing_ok=True)
    words = set() if why else board.words(text)
    return {"loads": not why, "why": re.sub(r"https?://\S+", "<url>", why or ""), "fraction": frac, "words": words}


def earlier(r: dict, key: str) -> bool | None:
    """Whether the earlier binary did well on a site. None if it did not but lost scripts: it ran beside other sites and
    is not loaded once more alone, so that may be the machine's doing."""
    return True if r.get(key) else None if r.get("refused") else False


def measure(rank: int, domain: str, binary: Path, prev: Path | None, out: Path) -> dict:
    url, d = "https://%s/" % domain, out / "sites" / domain
    rec = {"rank": rank, "site": domain}
    ch = chrome_load(url, d)
    hw = hiwave(binary, url, d / "h1", ch)
    crashes = [hw["cause"]] if hw["status"] == "crash" else []
    if ch["loads"] and not hw["loads"]:
        again = hiwave(binary, url, d / "h2", ch)
        crashes += [again["cause"]] if again["status"] == "crash" else []
        hw = {**again, "flaky": True, "first_cause": hw["cause"]} if again["loads"] else hw
        if not again["loads"] and prev:
            rec["previous"] = earlier(hiwave(prev, url, d / "p1", ch), "loads")
    elif ch["loads"] and hw.get("readable") is False and prev:
        rec["words_worse"] = earlier(hiwave(prev, url, d / "p1", ch), "readable")
        if rec["words_worse"]:   # live pages change from load to load: worse only if the words are missing a second time
            again = hiwave(binary, url, d / "h2", ch)
            crashes += [again["cause"]] if again["status"] == "crash" else []
            rec["words_worse"] = not again.get("readable")
    rec.update(chrome=ch["loads"], chrome_why=ch["why"], hiwave=hw, crashes=crashes)
    if hw.get("refused"):
        rec["reference"] = ch   # for settle_refused, which takes it out again
    print("%s %4d %-32s chrome=%s hiwave=%s %s" % (time.strftime("%T"), rank, domain, ch["loads"], hw["loads"], hw.get("cause", "")), flush=True)
    return rec


def measure_safe(rank: int, domain: str, binary: Path, prev: Path | None, out: Path, deadline: float) -> dict:
    """measure(), where whatever goes wrong costs this site only. Past the deadline or the disk floor it does not start."""
    rec = {"rank": rank, "site": domain}
    if time.time() > deadline:
        return {**rec, "skipped": "time limit"}
    floor = limits.get("DISK_NIGHTLY_MIN_GB")
    if shutil.disk_usage(out).free >> 30 < floor:
        return {**rec, "skipped": "disk under %d GB" % floor}
    try:
        return measure(rank, domain, binary, prev, out)
    except Exception as e:  # noqa: BLE001  one odd site must not cost the night
        print("%4d %s: harness error %s: %s" % (rank, domain, type(e).__name__, str(e)[:200]), flush=True)
        return {**rec, "error": type(e).__name__}
    finally:
        if not KEEP_FRAMES:
            shutil.rmtree(out / "sites" / domain, ignore_errors=True)


def settle_refused(rows: list[dict], binary: Path, out: Path) -> None:
    """Load each site that lost scripts beside the others once more, alone. That load is the site's result and its number
    of refused scripts, unless only the first one loaded. The first number and the machine's load are kept beside it."""
    end = time.time() + ALONE_MIN * 60
    for rec in rows:
        ch = rec.pop("reference", None)
        if ch is None:
            continue
        first, d = rec["hiwave"], out / "sites" / rec["site"]
        rec["refused_in_parallel"] = first["refused"]
        if time.time() > end:
            rec["alone"] = "time limit"
            continue
        rec["machine_load"] = round(os.getloadavg()[0], 1)
        try:
            again = hiwave(binary, "https://%s/" % rec["site"], d / "alone", ch)
        except Exception as e:  # noqa: BLE001  one odd site must not cost the night
            rec["alone"] = "harness error " + type(e).__name__
            continue
        finally:
            if not KEEP_FRAMES:
                shutil.rmtree(d, ignore_errors=True)
        if again["status"] == "crash":
            rec["crashes"].append(again["cause"])
        if again["loads"] or not first["loads"]:
            tries = {k: first[k] for k in ("flaky", "first_cause") if k in first}
            if again["loads"] and not first["loads"]:
                tries = {"flaky": True, "first_cause": first["cause"]}
            rec["hiwave"] = {**again, **tries}
            rec["alone"] = "counted"
        else:
            rec["hiwave"] = {**first, "flaky": True}
            rec["alone"] = "did not load"
        print("%s %4d %-32s alone: %d scripts refused, %d in parallel, machine load %s" % (
            time.strftime("%T"), rec["rank"], rec["site"], again["refused"], first["refused"], rec["machine_load"]), flush=True)


def refused_line(s: dict) -> str:
    """One site's line in the report's list of refused scripts."""
    alone = s.get("alone")
    how = "alone, at machine load %s; %d in parallel" % (s["machine_load"], s["refused_in_parallel"]) if alone == "counted" else \
        "in parallel only; the load alone gave no number: %s" % alone
    return "- %d %s: %d scripts (%s)%s" % (s["rank"], s["site"], s["hiwave"]["refused"], how, "" if s["hiwave"]["loads"] else ", and it did not load")


def offline_holds() -> bool:
    """The sandbox really stops a connection to the outside (tried, not assumed), and curl itself works."""
    get = ["/usr/bin/curl", "-s", "-m", "5", "-o", "/dev/null", "https://example.com/"]
    return subprocess.run(get, timeout=20).returncode == 0 and subprocess.run([*OFFLINE, *get], timeout=20).returncode != 0


def tasks(binary: Path, prev: Path | None, hars: Path, out: Path) -> tuple[list[dict], str]:
    """(rows, why none ran): the home-page tasks replayed offline from fixed recordings, both browsers. What HiWave fails
    is run with last night's binary too: the same bytes, so a pass there is a regression. run.py leaves in-site tasks out."""
    end = time.time() + TASKS_MIN * 60
    if not hars.is_dir():
        return [], "no recordings in the store"
    if not offline_holds():
        return [], "the offline sandbox could not be shown to work"

    def go(tag, b, only=None):
        try:
            subprocess.run([*OFFLINE, sys.executable, str(REPO / "tools/everyday_tasks/run.py"), "replay", "--bin", str(b), "--har-root",
                            str(hars), "--out", str(out / tag), *(["--only", ",".join(only)] if only else [])], timeout=max(1, end - time.time()))
            rows = json.loads((out / tag / "results.json").read_text())["tasks"]
        except (OSError, ValueError, subprocess.TimeoutExpired) as e:
            print("tasks %s: %s" % (tag, type(e).__name__), flush=True)
            return []
        return [r for r in rows if not r.get("not_run")]
    rows = go("tasks", binary)
    fail = [r["id"] for r in rows if r["hiwave"].get("pass") is not True]
    before = {r["id"]: r["hiwave"].get("pass") is True for r in go("tasks-prev", prev, fail)} if fail and prev else {}
    for r in rows:
        r["previous"] = before.get(r["id"])
    return rows, "" if rows else "the replay gave no result in %d min" % TASKS_MIN


def gate_domains() -> set[str]:
    """The sites the tip gate's live A/B loads: a break on another site is one it cannot see."""
    sites = json.loads((REPO / "websuite/realsite-top20.json").read_text())["sites"]
    return {base_domain(s["url"].split("/")[2]) for s in sites}


def base_domain(host: str) -> str:
    return ".".join(host.split(".")[-2:])   # enough for this list: its sites are all name.com or name.org


def differs(s: dict) -> str | None:
    """How HiWave's page differs from Chrome's, for a site Chrome loads; None if it does not by these measures."""
    if not s.get("chrome") or "hiwave" not in s:
        return None
    hw = s["hiwave"]
    if not hw["loads"]:
        return "does not load"
    why = ["first screen has %d%% of Chrome's words" % round(100 * hw.get("words", 0))] if hw.get("readable") is False else []
    return ", ".join(why + (["%d scripts refused" % hw["refused"]] if hw.get("refused") else []) + ([] if "readable" in hw else ["words not measured"])) or None


def new_break(s: dict) -> bool | None:
    """Whether the earlier binary did better the same night: a break, not an old gap. None: not known, because the site
    was not measured, Chrome did not load it, or no earlier binary gave an answer."""
    if not s.get("chrome") or "hiwave" not in s:
        return None
    if not differs(s):
        return False
    return s.get("words_worse") if s["hiwave"]["loads"] else s.get("previous")


def report(date: str, rows: list[dict], tk: list[dict], info: dict) -> str:
    sites = [s for s in rows if "hiwave" in s]
    real = [s for s in sites if s["chrome"]]
    miss = [s for s in real if not s["hiwave"]["loads"]]
    blocked = [s for s in miss if s["hiwave"].get("blocked")]
    worse = [s for s in real if new_break(s)]
    crash = [s for s in sites if s["crashes"]]
    cut = sorted((s for s in sites if s["hiwave"].get("refused")), key=lambda s: -s["hiwave"]["refused"])
    text = [s for s in real if "readable" in s["hiwave"]]
    blind = len(real) - len(miss) - len(text)   # they load, but Chrome shows no words on the first screen to compare with
    ok = lambda side: sum(1 for t in tk if t[side].get("pass") is True)  # noqa: E731
    tworse = [t for t in tk if t.get("previous")]
    pct = lambda a, b: "%d%%" % round(100 * a / b) if b else "n/a"  # noqa: E731
    L = ["# Nightly %s: does the browser work?" % date, "",
         "| | HiWave | Chrome 148 |", "|---|---|---|",
         "| sites that load, of the %d of %d Chrome loads tonight | %d (%s) | %d |" % (
             len(real), len(sites), len(real) - len(miss), pct(len(real) - len(miss), len(real)), len(real)),
         "| of the misses, blocked by the site (challenge or HTTP error) | %d | |" % len(blocked),
         "| of those that load, first screen has 80%% of Chrome's words | %d of %d%s | |" % (
             sum(s["hiwave"]["readable"] for s in text), len(text), ", %d not measured" % blind if blind else ""),
         "| home-page tasks that pass, on fixed recordings | %s | %s |" % (
             ("%d of %d" % (ok("hiwave"), len(tk)), "%d of %d" % (ok("chrome"), len(tk))) if tk else ("not run: " + info["tasks_why"], "")),
         "| sites that crashed it (first or second try) | %d | |" % len(crash),
         "| sites with scripts refused in the app's own limit | %d | |" % len(cut),
         "| worse than last night's binary | %s | |" % ("%d sites, %d tasks" % (len(worse), len(tworse)) if info["prev"] else "no earlier binary to compare"), "",
         "Part %d of %d of the list. Binary: %s; last night's %s. %d min." % (info["part"], PARTS, info["bin"], info["prev"] or "none", info["min"]), ""]
    lost = [s for s in rows if "hiwave" not in s]
    if lost:
        L += ["**Not measured: %d sites** (%s)." % (len(lost), ", ".join("%s: %s" % (s["site"], s.get("skipped") or s.get("error")) for s in lost[:12])
                                                   + (" ..." if len(lost) > 12 else "")), ""]
    if worse or tworse:
        L += ["## Worse than last night's binary", ""]
        L += ["- %s: %s%s" % (s["site"], s["hiwave"].get("cause") or differs(s), " (not one of the tip gate's sites)" if s.get("in_gate") is False else "") for s in worse]
        L += ["- task %s: %s" % (t["id"], t.get("note") or t["hiwave"].get("why") or "its check failed (%s steps failed)" % t["hiwave"].get("steps_failed"))
              for t in tworse] + [""]
    if crash:
        L += ["## Crashes", ""] + ["- %s: %s" % (s["site"], "; ".join(s["crashes"])) for s in crash] + [""]
    if cut:
        L += ["## Scripts refused in the app's own limit", "",
              "The limit is real time (%g s a load), so a slower or busier machine refuses more. The sites are in all counts above." % (board.app_budget_ms() / 1000), ""]
        L += [refused_line(s) for s in cut] + [""]
    beside = [s for s in sites if s.get("alone") == "counted" and not s["hiwave"].get("refused")]
    if beside:
        L += ["Lost scripts only while %d sites ran at once, none alone (not a loss): %s." % (
            PARALLEL, ", ".join("%s (%d)" % (s["site"], s["refused_in_parallel"]) for s in beside)), ""]
    if miss:
        L += ["## Sites Chrome loads and HiWave does not", ""]
        L += ["- %d %s: %s" % (s["rank"], s["site"], s["hiwave"]["cause"]) for s in sorted(miss, key=lambda s: s["rank"])] + [""]
    short = [s for s in real if s["hiwave"]["loads"] and s["hiwave"].get("readable") is False]
    if short:
        L += ["## Sites that load without much of Chrome's first screen", ""]
        L += ["- %d %s: %s" % (s["rank"], s["site"], differs(s)) for s in sorted(short, key=lambda s: s["rank"])] + [""]
    fail = [t for t in tk if t["hiwave"].get("pass") is not True]
    if fail:
        L += ["## Tasks that fail", ""] + ["- %s (Chrome %s) %s" % (t["id"], "passes" if t["chrome"].get("pass") else "fails too", t.get("note", ""))
                                           for t in fail] + [""]
    if tk:
        L += ["The tasks run with a capture's own settings, not the app's.", ""]
    flaky = [s["site"] for s in real if s["hiwave"].get("flaky")]
    if flaky:
        L += ["Loaded on one of two tries only: %s." % ", ".join(flaky), ""]
    return "\n".join(L)


def full_pass(rows: list[dict]) -> dict | None:
    """The first full pass of the list, from history rows: each part's first complete night added up. None until all ran."""
    first = {}
    for r in rows:
        if r.get("full"):
            first.setdefault(r["part"], r)
    if len(first) < PARTS:
        return None
    return {"nights": [min(r["date"] for r in first.values()), max(r["date"] for r in first.values())],
            **{k: sum(r[k] for r in first.values()) for k in ("sites", "chrome", "hiwave", "crashes")}}


def baseline_line(home: Path) -> str:
    """The report's line on the baseline; writes baseline.json the night the first full pass completes."""
    bp, hist = home / "baseline-app.json", home / "history.jsonl"
    rows = [json.loads(l) for l in hist.read_text().splitlines()] if hist.exists() else []
    rows = [r for r in rows if r.get("settings") == "app"]
    since = "Sites measured with the app's settings since %s; a jump from the nights before is the settings, not the browser. " % (
        rows[0]["date"] if rows else "tonight")
    old = home / "baseline.json"   # from nights without the app's settings: kept to be read, never compared
    if old.exists():
        b = json.loads(old.read_text())
        since += "Earlier baseline, other settings, not comparable (%s to %s): HiWave %d of the %d sites Chrome loads. " % (*b["nights"], b["hiwave"], b["chrome"])
    if not bp.exists():
        b = full_pass(rows)
        if b is None:
            return since + "Baseline: not set; %d of %d parts have run." % (len({r["part"] for r in rows if r.get("full")}), PARTS)
        bp.write_text(json.dumps(b, indent=1))
    b = json.loads(bp.read_text())
    return since + "Baseline (first full pass, %s to %s): HiWave %d of the %d sites Chrome loads." % (*b["nights"], b["hiwave"], b["chrome"])


def run(a) -> int:
    global KEEP_FRAMES
    KEEP_FRAMES = a.limit is not None
    store = Store()
    os.environ.setdefault("PARITY_CHROME_PATH", str(store.chrome))
    home = state_dir() / "nightly"
    date = time.strftime("%Y-%m-%d")
    out = home / date
    home.mkdir(parents=True, exist_ok=True)
    free = shutil.disk_usage(home).free >> 30
    src, what = (Path(a.bin), "given by hand") if a.bin else newest_bin(store)
    floor = limits.get("DISK_NIGHTLY_MIN_GB")
    if free < floor or not src or not src.exists():
        print("NOT RUN: %s" % ("%d GB free, needs %d" % (free, floor) if free < floor else "no capture binary"))
        return 1
    shutil.rmtree(out, ignore_errors=True)
    out.mkdir()
    binary, last = out / "parity-capture", home / "last-parity-capture"
    try:
        shutil.copy2(src, binary)
        prev = last if last.exists() and sha(last) != sha(binary) else None
        rows = [(int(r[0]), r[1]) for r in csv.reader(open(store.root / "sites/web1000.csv")) if r]
        part = a.part if a.part is not None else datetime.date.today().toordinal() % PARTS
        t0 = time.time()
        info = {"part": part, "bin": what + ", sha " + sha(binary), "prev": sha(last) if last.exists() else None, "min": 0,
                "tasks_why": "not finished"}
        with concurrent.futures.ThreadPoolExecutor(PARALLEL) as ex:
            got = list(ex.map(lambda r: measure_safe(*r, binary, prev, out, t0 + SITES_MIN * 60), tonight(rows, part)[:a.limit]))
        settle_refused(got, binary, out)
        try:
            gate = gate_domains()
        except (OSError, ValueError, LookupError) as e:   # the night's sites are worth more than this column
            print("in_gate not known: %s" % type(e).__name__, flush=True)
            gate = None
        for s in got:
            s.update(in_gate=None if gate is None else base_domain(s["site"]) in gate, differs=differs(s), new_break=new_break(s))
        write(out, home, date, got, [], info, t0)   # the sites are safe before a task runs
        tk, info["tasks_why"] = ([], "left out") if a.no_tasks else tasks(binary, prev, store.root / "tasks-hars", out)
        sites = [s for s in got if "hiwave" in s]
        real = [s for s in sites if s["chrome"]]
        with open(home / "history.jsonl", "a") as f:
            f.write(json.dumps({"date": date, "settings": "app", "full": len(sites) >= 0.9 * len(tonight(rows, part)), "part": part, "bin": info["bin"], "sites": len(sites),
                                "chrome": len(real), "hiwave": sum(s["hiwave"]["loads"] for s in real), "crashes": sum(bool(s["crashes"]) for s in sites),
                                "tasks": len(tk), "tasks_pass": sum(t["hiwave"].get("pass") is True for t in tk)}) + "\n")
        print(write(out, home, date, got, tk, info, t0))
        shutil.copy2(binary, last)
    finally:
        binary.unlink(missing_ok=True)
        if not KEEP_FRAMES:
            shutil.rmtree(out / "sites", ignore_errors=True)
    for old in sorted(p for p in home.iterdir() if re.fullmatch(r"\d{4}-\d\d-\d\d", p.name))[:-KEEP_NIGHTS]:
        shutil.rmtree(old)
    return 0


def write(out: Path, home: Path, date: str, got: list[dict], tk: list[dict], info: dict, t0: float) -> str:
    info["min"] = int(time.time() - t0) // 60
    text = report(date, got, tk, info) + "\n" + baseline_line(home) + "\n" + cleanup.daily_line() + "\n"
    (out / "results.json").write_text(json.dumps({"info": info, "sites": got, "tasks": tk}, indent=1))
    (out / "report.md").write_text(text)
    (home.parent / "nightly-latest.md").write_text(text)
    return text


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("poll")
    p = sub.add_parser("run")
    p.add_argument("--bin")
    p.add_argument("--limit", type=int)
    p.add_argument("--part", type=int)
    p.add_argument("--no-tasks", action="store_true")
    a = ap.parse_args(argv)
    return poll() if a.cmd == "poll" else run(a)


if __name__ == "__main__":
    sys.exit(main())
