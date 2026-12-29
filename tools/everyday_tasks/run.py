#!/usr/bin/env python3
"""EVERYDAY-TASKS v1 (docs/everyday-tasks-v1.md): can a person do the ordinary things on the board's top
20 sites in HiWave, as they can in Chrome 148?

  run.py record --bin <parity-capture> --har-root DIR [--only ID,...] [--in-site]
  run.py replay --bin <parity-capture> --har-root DIR --out DIR [--only ID,...] [--in-site]
  run.py table <results.json>

record: each task once LIVE in each browser, Chrome first, with the HAR recorded to
  <har-root>/<task>/{chrome,rustkit}.har.gz (recordings stay on the machine that made them). A task
  starts on its site's board URL (websuite/realsite-top25.json) and nowhere else; hosts are paced
  (--gap-s between loads of one host).
replay: each browser replays its own recording (HiWave: parity-capture --actions through develop's
  tools/replay/server.py; Chrome: tools/everyday_tasks/chrome_tasks.mjs with routeFromHAR) and the
  task's pass check decides. Writes <out>/results.json (every number, the Chrome build) and
  <out>/table.md (the nightly table).

Tasks marked `in_site` (they open a page beyond the recorded home page) need the owner's answer on live
recording of in-site pages (D1); until it is relayed they are `not run (D1)` unless --in-site is given.
The steps are parity-capture --actions steps; the check is one JS expression both browsers evaluate.
Results carry shapes only: pass/fail, counts, step statuses, never page text or URLs with queries.
"""
from __future__ import annotations

import argparse
import gzip
import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(REPO / "tools" / "nav_sweep"))
sys.path.insert(0, str(REPO / "scripts"))

TASKS = HERE / "tasks.json"
SITES = REPO / "websuite" / "realsite-top25.json"
WIDTH, HEIGHT = 1280, 800
SETTLE_MS = 2000
CAPTURE_TIMEOUT_MS = 30000
NOT_RUN_D1 = "not run (D1)"


def load_tasks(path: Path = TASKS) -> list[dict]:
    """The tasks, each with `expr`: its check with the file's prelude in scope (what both browsers run)."""
    data = json.loads(path.read_text())
    for t in data["tasks"]:
        t["expr"] = full_check(data.get("prelude", ""), t.get("check", ""))
    return data["tasks"]


def full_check(prelude: str, check: str) -> str:
    return "(function(){ %s\n return (%s); })()" % (prelude, check)


def board_urls(path: Path = SITES) -> dict[str, str]:
    return {s["id"]: s["url"] for s in json.loads(path.read_text())["sites"]}


def validate(tasks: list[dict], urls: dict[str, str]) -> list[str]:
    """What is wrong with the task list (empty when nothing): every task starts on its site's board URL,
    has steps and a check, and ids are unique."""
    errs, seen = [], set()
    for t in tasks:
        tid = t.get("id")
        if tid in seen:
            errs.append("%s: duplicate id" % tid)
        seen.add(tid)
        if t.get("site") not in urls:
            errs.append("%s: site %r is not on the board list" % (tid, t.get("site")))
        elif t.get("url", urls[t["site"]]) != urls[t["site"]]:
            errs.append("%s: starts somewhere other than its board URL" % tid)
        if not t.get("check"):
            errs.append("%s: no pass check" % tid)
        if "R" in t.get("legs", "R") and not isinstance(t.get("steps"), list):
            errs.append("%s: no steps" % tid)
    return errs


def selected(tasks: list[dict], only: str | None, in_site: bool) -> list[tuple[dict, str | None]]:
    """(task, why it is not run or None) for the replay leg's tasks."""
    want = set(only.split(",")) if only else None
    out = []
    for t in tasks:
        if want is not None and t["id"] not in want:
            continue
        if "R" not in t.get("legs", "R"):
            continue
        out.append((t, NOT_RUN_D1 if t.get("in_site") and not in_site else None))
    return out


def check_step(check: str) -> dict:
    """The pass check as parity-capture's last step: the same expression Chrome evaluates."""
    return {"type": "eval", "label": "check",
            "text": "(function(){ try { return String(!!(%s)); } catch (e) { return 'error'; } })()" % check}


def hiwave_actions(task: dict) -> list[dict]:
    # The settle Chrome gets after its load (chrome_tasks.mjs settle_ms), then the steps, then the check.
    return [{"type": "live", "ms": SETTLE_MS}] + list(task["steps"]) + [check_step(task["expr"])]


def check_value(res: dict) -> bool | None:
    """The check's answer from parity-capture's result: True/False, None when it did not run."""
    for a in res.get("action_results") or []:
        if a.get("label") == "check":
            v = a.get("value") or ""
            return True if '"true"' in v else False if '"false"' in v else None
    return None


def step_failures(steps: list[dict]) -> int:
    return sum(1 for s in steps if s.get("status") not in (None, "ok") and s.get("label") != "check")


def wait_for_load(max_load: float) -> None:
    while os.getloadavg()[0] > max_load:
        time.sleep(5)


class Pacer:
    """At least gap_s between the ends of two live loads of one host (as the board paces)."""

    def __init__(self, gap_s: float, clock=time.monotonic, sleep=time.sleep):
        self.gap_s, self.clock, self.sleep, self.last = gap_s, clock, sleep, {}

    def wait(self, url: str) -> None:
        host = urlsplit(url).hostname or ""
        if host in self.last:
            left = self.gap_s - (self.clock() - self.last[host])
            if left > 0:
                self.sleep(left)

    def mark(self, url: str) -> None:
        self.last[urlsplit(url).hostname or ""] = self.clock()


def chrome_why(c: dict) -> str | None:
    """Why Chrome gave no answer. A replay that reached for the network says so in full."""
    if c.get("pass") is not None:
        return None
    error = str(c.get("error") or "")
    return error[:300] if error.startswith("stay_offline:") else "error" if error else "check did not run"


def run_chrome(spec: dict, work: Path) -> dict:
    src, dst = work / "chrome-in.json", work / "chrome-out.json"
    src.write_text(json.dumps(spec))
    try:
        subprocess.run(["node", str(HERE / "chrome_tasks.mjs"), str(src), str(dst)], capture_output=True,
                       text=True, timeout=120 + 30 * len(spec.get("steps") or []))
        return json.loads(dst.read_text())
    except (subprocess.TimeoutExpired, OSError, ValueError) as e:
        return {"pass": None, "error": type(e).__name__}
    finally:
        src.unlink(missing_ok=True)
        dst.unlink(missing_ok=True)


def run_hiwave(binary: str, task: dict, url: str, work: Path, extra: list[str]) -> dict:
    acts = work / "actions.json"
    acts.write_text(json.dumps(hiwave_actions(task)))
    cmd = [binary, "--url", url, "--width", str(WIDTH), "--height", str(HEIGHT),
           "--timeout-ms", str(CAPTURE_TIMEOUT_MS), "--actions", str(acts)] + extra
    started = time.time()
    try:
        p = subprocess.run(cmd, capture_output=True, text=True, timeout=CAPTURE_TIMEOUT_MS / 1000 + 120)
        lines = [l for l in p.stdout.splitlines() if l.strip().startswith("{")]
        res = json.loads(lines[-1]) if lines else {"status": "crash", "exit": p.returncode}
    except subprocess.TimeoutExpired:
        res = {"status": "timeout"}
    res["wall_s"] = round(time.time() - started, 1)
    return res


def gz(src: Path, dst: Path) -> bool:
    """Zip a recording into the archive without its secrets: the board's `realsite_har.strip_secrets`
    (allow-listed request headers only, no Cookie / Set-Cookie / Authorization, empty cookie arrays, no
    POST bodies). Playwright's recordHar keeps them all; bodies stay, replay serves them."""
    if not src.exists():
        return False
    import realsite_har  # scripts/
    har = json.loads(src.read_text(encoding="utf-8"))
    for entry in (har.get("log") or {}).get("entries") or []:
        realsite_har.strip_secrets(entry)
    with gzip.open(dst, "wt", encoding="utf-8") as g:
        json.dump(har, g)
    src.unlink()
    return True


def record(args) -> int:
    """Performs each task's steps on the LIVE site (it clicks and types, login fields included), so it needs the owner's
    word: page loads are all that is approved (2026-12-21)."""
    if not args.owner_approved_live_steps:
        print("record clicks and types on live sites; the owner has approved page loads only. Use replay.", file=sys.stderr)
        return 2
    urls = board_urls()
    pacer = Pacer(args.gap_s)
    root = Path(args.har_root)
    for task, skip in selected(load_tasks(), args.only, args.in_site):
        if skip:
            print("%-24s %s" % (task["id"], skip))
            continue
        url = urls[task["site"]]
        out = root / task["id"]
        out.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory() as d:
            work = Path(d)
            # Chrome first: the reference.
            wait_for_load(args.max_load)
            pacer.wait(url)
            c = run_chrome({"url": url, "width": WIDTH, "height": HEIGHT, "settle_ms": SETTLE_MS,
                            "steps": task["steps"], "check": task["expr"],
                            "record_har": str(work / "chrome.har")}, work)
            pacer.mark(url)
            wait_for_load(args.max_load)
            pacer.wait(url)
            h = run_hiwave(args.bin, task, url, work, ["--dump-har", str(work / "rustkit.har")])
            pacer.mark(url)
            got = [gz(work / "chrome.har", out / "chrome.har.gz"), gz(work / "rustkit.har", out / "rustkit.har.gz")]
        # The live checks: a replay fail is a task fail when the browser failed live too (classify).
        (out / "live.json").write_text(json.dumps({"chrome": c.get("pass"), "hiwave": check_value(h)}))
        print("%-24s recorded chrome=%s hiwave=%s (live check: chrome %s, hiwave %s)" % (
            task["id"], got[0], got[1], c.get("pass"), check_value(h)))
    return 0


def classify(task: dict, hw: dict, ch: dict) -> str:
    """The note column: expected-fail, not comparable (a failing replay that missed requests), or ''."""
    notes = []
    if task.get("expected_fail"):
        notes.append("expected-fail (%s)" % task["expected_fail"])
    for name, side in (("HiWave", hw), ("Chrome", ch)):
        # Misses explain a replay fail only when this browser passed the task live, when it was recorded.
        if side.get("pass") is False and side.get("misses") and side.get("live") is not False:
            notes.append("%s not comparable (%d replay misses)" % (name, side["misses"]))
        if side.get("pass") is None and side.get("why"):
            notes.append("%s %s" % (name, side["why"]))
    return "; ".join(notes)


def replay(args) -> int:
    from sweep import Replay  # tools/nav_sweep: develop's tools/replay/server.py for one HAR

    urls = board_urls()
    root, out = Path(args.har_root), Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    results = {"chrome_version": None, "tasks": []}
    for task, skip in selected(load_tasks(), args.only, args.in_site):
        row = {"id": task["id"], "site": task["site"], "title": task.get("title", ""),
               "expected_fail": task.get("expected_fail"), "hiwave": {}, "chrome": {}}
        results["tasks"].append(row)
        if skip:
            row["not_run"] = skip
            continue
        url = urls[task["site"]]
        hdir = root / task["id"]
        try:
            live = json.loads((hdir / "live.json").read_text())
        except (OSError, ValueError):
            live = {}
        with tempfile.TemporaryDirectory() as d:
            work = Path(d)
            chrome_har = hdir / "chrome.har.gz"
            if chrome_har.exists():
                plain = work / "chrome.har"
                with gzip.open(chrome_har, "rb") as f:
                    plain.write_bytes(f.read())
                wait_for_load(args.max_load)
                c = run_chrome({"url": url, "width": WIDTH, "height": HEIGHT, "settle_ms": SETTLE_MS,
                                "steps": task["steps"], "check": task["expr"], "replay_har": str(plain)}, work)
                plain.unlink(missing_ok=True)
                results["chrome_version"] = results["chrome_version"] or c.get("version")
                row["chrome"] = {"pass": c.get("pass"), "misses": c.get("misses", 0),
                                 "steps_failed": step_failures(c.get("steps") or []),
                                 "why": chrome_why(c)}
            else:
                row["chrome"] = {"pass": None, "why": "no recording"}
            rk_har = hdir / "rustkit.har.gz"
            if rk_har.exists():
                rep = Replay(rk_har, work)
                try:
                    wait_for_load(args.max_load)
                    # No proxy, no run: without it the steps would go to the live site.
                    h = run_hiwave(args.bin, task, url, work, ["--replay-proxy", rep.proxy]) if rep.proxy else {"status": "no replay server"}
                    misses = rep.miss_count()
                finally:
                    rep.close()
                v = check_value(h)
                row["hiwave"] = {"pass": v, "misses": misses, "wall_s": h.get("wall_s"),
                                 "steps_failed": step_failures(h.get("action_results") or []),
                                 "why": None if v is not None else h.get("status") or "check did not run"}
            else:
                row["hiwave"] = {"pass": None, "why": "no recording"}
        row["hiwave"]["live"], row["chrome"]["live"] = live.get("hiwave"), live.get("chrome")
        row["note"] = classify(task, row["hiwave"], row["chrome"])
        print("%-24s hiwave=%s chrome=%s %s" % (task["id"], row["hiwave"].get("pass"), row["chrome"].get("pass"), row["note"]))
    (out / "results.json").write_text(json.dumps(results, indent=1))
    (out / "table.md").write_text(table(results))
    return 0


def frames_cell(r: dict) -> str:
    """Dropped frames during the task's scroll, HiWave / Chrome (SCROLL-FRAMES; the W leg fills them)."""
    h, c = (r.get("hiwave") or {}).get("scroll"), (r.get("chrome") or {}).get("scroll")
    if not h and not c:
        return "n/a (W leg)"
    side = lambda s: "%d of %d" % (s["dropped"], s["frames"]) if s else "—"  # noqa: E731
    return "%s / %s" % (side(h), side(c))


def cell(side: dict) -> str:
    p = side.get("pass")
    return "pass" if p is True else "FAIL" if p is False else "—" if not side else "no result"


def table(results: dict) -> str:
    """The nightly table. Responsiveness columns read n/a until the real-window leg and SCROLL-FRAMES land."""
    rows = results.get("tasks") or []
    run = [r for r in rows if not r.get("not_run")]
    hp = sum(1 for r in run if r["hiwave"].get("pass") is True)
    cp = sum(1 for r in run if r["chrome"].get("pass") is True)
    lines = ["### Everyday tasks (replay; Chrome %s)" % (results.get("chrome_version") or "?"), "",
             "HiWave %d/%d pass, Chrome %d/%d pass; %d not run." % (hp, len(run), cp, len(run), len(rows) - len(run))]
    # SCROLL-FRAMES reads the frame log; the real-window leg measures what logging costs (off vs on).
    if results.get("frame_log_cost"):
        lines.append("Frame log cost (same scroll, log off vs on): %s." % results["frame_log_cost"])
    lines += ["",
             "| task | HiWave | Chrome | input→frame p95 (HiWave / Chrome) | dropped frames (HiWave / Chrome) | note |",
             "|---|---|---|---|---|---|"]
    for r in rows:
        if r.get("not_run"):
            lines.append("| %s | — | — | — | — | %s |" % (r["id"], r["not_run"]))
            continue
        lines.append("| %s | %s | %s | n/a (W leg) | %s | %s |" % (
            r["id"], cell(r["hiwave"]), cell(r["chrome"]), frames_cell(r), r.get("note", "")))
    return "\n".join(lines) + "\n"


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    for name in ("record", "replay"):
        p = sub.add_parser(name)
        p.add_argument("--bin", required=True, help="parity-capture binary")
        p.add_argument("--har-root", required=True)
        p.add_argument("--only", help="comma-separated task ids")
        p.add_argument("--in-site", action="store_true", help="also the tasks that open in-site pages (D1)")
        p.add_argument("--max-load", type=float, default=14.0)
        if name == "record":
            p.add_argument("--owner-approved-live-steps", action="store_true", help="only with the owner's approval")
            p.add_argument("--gap-s", type=float, default=2.0, help="seconds between live loads of one host")
        else:
            p.add_argument("--out", required=True)
    t = sub.add_parser("table")
    t.add_argument("results")
    sub.add_parser("validate")
    args = ap.parse_args(argv)
    if args.cmd == "table":
        sys.stdout.write(table(json.loads(Path(args.results).read_text())))
        return 0
    errs = validate(load_tasks(), board_urls())
    if errs:
        print("\n".join(errs), file=sys.stderr)
        return 2
    if args.cmd == "validate":
        return 0
    return record(args) if args.cmd == "record" else replay(args)


if __name__ == "__main__":
    sys.exit(main())
