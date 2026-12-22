#!/usr/bin/env python3
"""The nightly that asks whether the browser works: 100 of the 1,000 sites (home pages, live) and the home-page everyday
tasks, HiWave beside Chrome 148, in one page of results.

    nightly_sites.py poll             launchd (nightly_sites.plist): queue tonight's job in the serial queue
    nightly_sites.py run [--bin B] [--limit N] [--part K] [--no-tasks]
                                      the job. The binary is the newest tip gate's (scripts/gate/tip.py) unless --bin

The list is <store>/sites/web1000.csv (`rank,domain`; not in the tree). Night K takes every tenth rank, so each night
has popular and rare sites and ten nights cover the list. A site counts when Chrome loads it that night: no error page,
no HTTP error, a frame that is not blank. HiWave loads it when its capture ends ok, its document is not an HTTP error
and its frame is not blank against Chrome's (realsite_board.frame_is_blank). A miss is tried again once.
WORSE is measured, not remembered: a site HiWave misses twice is loaded with last night's binary too, the same minute.
The first full pass (each of the ten parts once, both browsers on the same night) is the baseline, <state dir>/nightly/
baseline.json. The 12-04 run used another harness and site set: its rates are history, never set beside these.
Pages are only loaded: no clicks on sites, no in-site tasks. Results: <state dir>/nightly/<date>/, nightly-latest.md.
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
sys.path[:0] = [str(HERE), str(REPO / "scripts")]
import realsite_board as board  # noqa: E402
from store import Store  # noqa: E402

PARTS = 10
PARALLEL = 3
KEEP_FRAMES = False   # a trial (--limit) keeps every frame beside Chrome's, to be looked at
KEEP_NIGHTS = 14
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


def newest_bin(store) -> Path | None:
    """The capture binary of the newest tip run that built one (a RED run's too: it is what develop is)."""
    runs = sorted((int(p.name[5:]), p) for p in (store.root / "runs").glob("batch*") if p.name[5:].isdigit() and int(p.name[5:]) > 20000000)
    return next((p / "bins/parity-capture" for _, p in reversed(runs) if (p / "bins/parity-capture").exists()), None)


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
        return "refused: the site answered HiWave with HTTP %s" % http_error(res)
    ev = res.get("event_summary") or {}
    first = script_error(scripts)
    if first:
        return "blank; first script error: " + first
    if ev.get("unsupported_apis"):
        return "blank; unsupported: " + ", ".join(sorted(ev["unsupported_apis"])[:4])
    if ev.get("failures_by_stage"):
        return "blank; requests failed: " + ", ".join("%s %d" % kv for kv in sorted(ev["failures_by_stage"].items()))
    return "blank; no error logged"


def hiwave(binary: Path, url: str, d: Path, chrome: dict) -> dict:
    """One capture as the app loads a page (shield on, 3 s of live turns, the page's own navigations followed)."""
    d.mkdir(parents=True, exist_ok=True)
    frame, dl, scripts = d / "f.ppm", d / "dl.json", d / "scripts.json"
    t0 = time.time()
    res, err, code = board.run_json(
        [str(binary), "--url", url, "--width", "1280", "--height", "800", "--timeout-ms", "40000", "--live-ms", "3000", "--shield",
         "--follow-script-navigation", "3", "--event-summary", "--dump-frame", str(frame), "--dump-display-list", str(dl),
         "--dump-scripts", str(scripts)], timeout=60)
    res = res or {"status": "timeout" if "killed" in (err or "") else "crash", "error": err}
    loads, why, _ = board.rustkit_loads(res, err, frame, chrome["fraction"])
    loads = bool(loads and not http_error(res))
    out = {"loads": loads, "status": "crash" if is_crash(res) else res["status"], "exit": code, "s": round(time.time() - t0, 1)}
    if loads and chrome["words"]:
        got = board.words(board.rustkit_viewport_text(dl, 1280, 800))
        out["readable"] = len(chrome["words"] & got) / len(chrome["words"]) >= board.READABLE_MIN
    if not loads:
        out["cause"] = cause(res, scripts, why)
    if not KEEP_FRAMES:
        frame.unlink(missing_ok=True)   # 3 MB a site
        dl.unlink(missing_ok=True)
    return out


def chrome_load(url: str, d: Path) -> dict:
    d.mkdir(parents=True, exist_ok=True)
    png, txt = d / "chrome.png", d / "chrome.json"
    c = board.chrome_capture(url, png, txt, 1280, 800, None)
    why = board.oracle_blocked(c) or (None if c.get("status") == "ok" and png.exists() else str(c.get("error"))[:120])
    if not why and c.get("nav_error"):
        why = str(c["nav_error"])[:120]
    frac = None if why else board.oracle_fraction(png)
    if not why and (frac is None or frac < board.BLANK_MIN_FRACTION):
        why = "blank in Chrome"
    words = set() if why else board.words(json.loads(txt.read_text(errors="replace"))["text"])
    return {"loads": not why, "why": re.sub(r"https?://\S+", "<url>", why or ""), "fraction": frac, "words": words}


def measure(rank: int, domain: str, binary: Path, prev: Path | None, out: Path) -> dict:
    url, d = "https://%s/" % domain, out / "sites" / domain
    rec = {"rank": rank, "site": domain}
    ch = chrome_load(url, d)
    hw = hiwave(binary, url, d / "h1", ch)
    if ch["loads"] and not hw["loads"]:
        again = hiwave(binary, url, d / "h2", ch)
        hw = {**again, "flaky": True, "first_cause": hw["cause"]} if again["loads"] else hw
        if not again["loads"] and prev:
            rec["previous"] = hiwave(prev, url, d / "p1", ch)["loads"]
    rec.update(chrome=ch["loads"], chrome_why=ch["why"], hiwave=hw)
    print("%s %4d %-32s chrome=%s hiwave=%s %s" % (time.strftime("%T"), rank, domain, ch["loads"], hw["loads"], hw.get("cause", "")), flush=True)
    return rec


def tasks(binary: Path, out: Path, prev: dict) -> list[dict]:
    """The home-page everyday tasks: recorded live and replayed, both browsers. A task HiWave fails that passed last
    night is recorded and run again once. In-site tasks stay off (run.py leaves them out without --in-site)."""
    def go(tag, only=None):
        for cmd, extra in (("record", []), ("replay", ["--out", str(out / tag)])):
            subprocess.run([sys.executable, str(REPO / "tools/everyday_tasks/run.py"), cmd, "--bin", str(binary), "--har-root",
                            str(out / (tag + "-hars")), *extra, *(["--only", ",".join(only)] if only else [])], timeout=3600)
        try:
            return [t for t in json.loads((out / tag / "results.json").read_text())["tasks"] if not t.get("not_run")]
        except (OSError, ValueError):
            return []
        finally:
            shutil.rmtree(out / (tag + "-hars"), ignore_errors=True)
    rows = go("tasks")
    lost = [t["id"] for t in rows if t["hiwave"].get("pass") is not True and prev.get(t["id"])]
    again = {t["id"]: t for t in go("tasks-again", lost)} if lost else {}
    return [again.get(t["id"], t) if (again.get(t["id"]) or {}).get("hiwave", {}).get("pass") is True else t for t in rows]


def report(date: str, sites: list[dict], tk: list[dict], prev_tasks: dict, info: dict) -> str:
    real = [s for s in sites if s["chrome"]]
    miss = [s for s in real if not s["hiwave"]["loads"]]
    worse = [s for s in miss if s.get("previous")]
    crash = [s for s in sites if s["hiwave"]["status"] == "crash"]
    text = [s for s in real if "readable" in s["hiwave"]]
    ok = lambda side: sum(1 for t in tk if t[side].get("pass") is True)  # noqa: E731
    tworse = [t for t in tk if t["hiwave"].get("pass") is not True and prev_tasks.get(t["id"])]
    pct = lambda a, b: "%d%%" % round(100 * a / b) if b else "n/a"  # noqa: E731
    L = ["# Nightly %s: does the browser work?" % date, "",
         "| | HiWave | Chrome 148 |", "|---|---|---|",
         "| sites that load, of the %d of %d Chrome loads tonight | %d (%s) | %d |" % (
             len(real), len(sites), len(real) - len(miss), pct(len(real) - len(miss), len(real)), len(real)),
         "| of those, first screen has 80%% of Chrome's words | %d of %d | |" % (sum(s["hiwave"]["readable"] for s in text), len(text)),
         "| home-page tasks that pass | %d of %d | %d of %d |" % (ok("hiwave"), len(tk), ok("chrome"), len(tk)),
         "| crashes | %d | |" % len(crash),
         "| worse than last night | %s | |" % ("%d sites, %d tasks" % (len(worse), len(tworse)) if info["prev"]
                                               else "sites: no earlier binary to compare; %d tasks" % len(tworse)), "",
         "Part %d of %d of the list. Binary %s, last night's %s. %d min." % (info["part"], PARTS, info["bin"], info["prev"] or "none", info["min"]), ""]
    if worse or tworse:
        L += ["## Worse than last night", ""]
        L += ["- %s: %s" % (s["site"], s["hiwave"]["cause"]) for s in worse]
        L += ["- task %s: %s" % (t["id"], t.get("note") or t["hiwave"].get("why") or "its check failed (%s steps failed)" % t["hiwave"].get("steps_failed"))
              for t in tworse] + [""]
    if crash:
        L += ["## Crashes", ""] + ["- %s: %s" % (s["site"], s["hiwave"].get("cause", "")) for s in crash] + [""]
    if miss:
        L += ["## Sites Chrome loads and HiWave does not", ""]
        L += ["- %d %s: %s" % (s["rank"], s["site"], s["hiwave"]["cause"]) for s in sorted(miss, key=lambda s: s["rank"])] + [""]
    fail = [t for t in tk if t["hiwave"].get("pass") is not True]
    if fail:
        L += ["## Tasks that fail", ""] + ["- %s (Chrome %s) %s" % (t["id"], "passes" if t["chrome"].get("pass") else "fails too", t.get("note", ""))
                                           for t in fail] + [""]
    flaky = [s["site"] for s in real if s["hiwave"].get("flaky")]
    if flaky:
        L += ["Loaded on the second try only: %s." % ", ".join(flaky), ""]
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
    bp, hist = home / "baseline.json", home / "history.jsonl"
    rows = [json.loads(l) for l in hist.read_text().splitlines()] if hist.exists() else []
    if not bp.exists():
        b = full_pass(rows)
        if b is None:
            return "Baseline: not set; %d of %d parts have run." % (len({r["part"] for r in rows if r.get("full")}), PARTS)
        bp.write_text(json.dumps(b, indent=1))
    b = json.loads(bp.read_text())
    return "Baseline (first full pass, %s to %s): HiWave %d of the %d sites Chrome loads." % (*b["nights"], b["hiwave"], b["chrome"])


def run(a) -> int:
    global KEEP_FRAMES
    KEEP_FRAMES = a.limit is not None
    store = Store()
    os.environ.setdefault("PARITY_CHROME_PATH", str(store.chrome))
    home = state_dir() / "nightly"
    date = time.strftime("%Y-%m-%d")
    out = home / date
    shutil.rmtree(out, ignore_errors=True)
    out.mkdir(parents=True)
    src = Path(a.bin) if a.bin else newest_bin(store)
    if not src or not src.exists():
        print("NOT RUN: no capture binary")
        return 1
    binary, last = out / "parity-capture", home / "last-parity-capture"
    shutil.copy2(src, binary)
    prev = last if last.exists() and sha(last) != sha(binary) else None
    rows = [(int(r[0]), r[1]) for r in csv.reader(open(store.root / "sites/web1000.csv")) if r]
    part = a.part if a.part is not None else datetime.date.today().toordinal() % PARTS
    todo = tonight(rows, part)[:a.limit]
    t0 = time.time()
    with concurrent.futures.ThreadPoolExecutor(PARALLEL) as ex:
        sites = list(ex.map(lambda r: measure(*r, binary, prev, out), todo))
    tp = home / "tasks-last.json"
    prev_tasks = json.loads(tp.read_text()) if tp.exists() else {}
    tk = [] if a.no_tasks else tasks(binary, out, prev_tasks)
    info = {"part": part, "bin": sha(binary), "prev": sha(last) if last.exists() else None, "min": int(time.time() - t0) // 60}
    real = [s for s in sites if s["chrome"]]
    with open(home / "history.jsonl", "a") as f:
        f.write(json.dumps({"date": date, "full": a.limit is None, **info, "sites": len(sites), "chrome": len(real), "hiwave": sum(s["hiwave"]["loads"] for s in real),
                            "crashes": sum(s["hiwave"]["status"] == "crash" for s in sites),
                            "tasks": len(tk), "tasks_pass": sum(t["hiwave"].get("pass") is True for t in tk)}) + "\n")
    text = report(date, sites, tk, prev_tasks, info) + "\n" + baseline_line(home) + "\n"
    (out / "results.json").write_text(json.dumps({"info": info, "sites": sites, "tasks": tk}, indent=1))
    (out / "report.md").write_text(text)
    (state_dir() / "nightly-latest.md").write_text(text)
    shutil.copy2(binary, last)
    if tk:
        tp.write_text(json.dumps({t["id"]: t["hiwave"].get("pass") is True for t in tk}))
    if not KEEP_FRAMES:
        shutil.rmtree(out / "sites", ignore_errors=True)
    binary.unlink()
    for old in sorted(p for p in home.iterdir() if re.fullmatch(r"\d{4}-\d\d-\d\d", p.name))[:-KEEP_NIGHTS]:
        shutil.rmtree(old)
    print(text)
    return 0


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
