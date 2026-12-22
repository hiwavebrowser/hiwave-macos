#!/usr/bin/env python3
"""The gate on develop's tip: PRs land one by one, so nothing else runs the full gate over what landed together.

    tip.py poll              launchd (tip.plist): queue what this hour calls for (SLOTS); --slot NAME forces one
    tip.py run [--day]       the job: gate the tip against the last tip (or batch) whose gate was green, every stage,
                             a red one included; write the report; bank the outputs when green
    tip.py report RUN_DIR    print a run's report again

One state file, <store>/tip.json: {"good": bank number, "good_sha": develop commit it banked, "last_sha": last gated}.
A run is skipped when develop has not moved since the last one. Its number is yymmddhh, so its config, run dir and
bank sit beside the batches'. The checkout is $GATE_ARTIFACT_DIR/tipgate-wt with its own target (docs/GATES.md).
"""
from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import parse  # noqa: E402
import stages  # noqa: E402
from store import Store  # noqa: E402

REPO_SLUG = "hiwavebrowser/hiwave-macos"
SLOTS = {22: "night", 20: "night", 13: "day", 2: "periodic"}   # periodic: the stress nightly and the full real window x2
DISK_FLOOR_GB = 120        # a run grows its target by up to 40 GB
TARGET_MAX_GB = 60         # past this the target is dropped and built again
MIN_GAP_H = 8              # a gate holds the lane jobs: none is queued or run this soon after the last one ended
KEEP_RUNS = 4              # tip run dirs kept; one is ~2 GB
FIRST_TIP = 20000000       # numbers from here up are tip runs, below are batches
DAY_SKIP = ("campaign", "board")   # they caught nothing in four weeks: once a night is enough
JOB = """#!/bin/bash
# develop's tip through the full gate (queued by scripts/gate/tip.py). a-gate*: lane jobs wait while it runs.
export PATH=$HOME/.venvs/gate/bin:/opt/homebrew/bin:/opt/homebrew/opt/rustup/bin:$PATH
export GIT_TERMINAL_PROMPT=0 GIT_ASKPASS=/usr/bin/false CARGO_INCREMENTAL=0
exec python "%s" run%s
"""


def say(msg):
    print("[%s] %s" % (time.strftime("%F %T"), msg), flush=True)


def state_dir() -> Path:
    return Path(os.environ.get("GATE_STATE_DIR", Path.home() / "repos/gate-state"))


def queue_dir() -> Path:
    return Path(os.environ.get("GATE_QUEUE_DIR") or state_dir() / "queue")


def checkout() -> Path:
    return Path(os.environ.get("GATE_ARTIFACT_DIR") or state_dir() / "artifacts") / "tipgate-wt"


def git(wt, *args) -> str:
    r = subprocess.run(["git", "-C", str(wt), *args], capture_output=True, text=True)
    if r.returncode:
        raise RuntimeError("git %s: %s" % (" ".join(args), r.stderr.strip()[:300]))
    return r.stdout.strip()


def queue_job(name: str, body: str) -> bool:
    """Put a job in the serial queue unless one of that name is there or already ran."""
    q = queue_dir()
    if (q / (name + ".cmd")).exists() or (q / "done" / (name + ".log")).exists():
        say("%s is queued or ran already" % name)
        return False
    tmp = q / (name + ".cmd.tmp")
    tmp.write_text(body)
    tmp.rename(q / (name + ".cmd"))
    say("queued %s" % name)
    return True


def hours_since_gate(store) -> float | None:
    """Hours since the last tip gate that got past its merge ended (its run dir's tip.json), or None."""
    ends = []
    for p in (store.root / "runs").glob("batch*/tip.json"):
        try:
            if "merge" in json.loads((p.parent / "state.json").read_text()).get("done", []):
                ends.append(p.stat().st_mtime)
        except (OSError, ValueError):
            continue
    return (time.time() - max(ends)) / 3600 if ends else None


def too_soon(store) -> str | None:
    h = hours_since_gate(store)
    return "a tip gate ended %.1f h ago (under %d h)" % (h, MIN_GAP_H) if h is not None and h < MIN_GAP_H else None


def poll(slot: str | None) -> int:
    slot = slot or SLOTS.get(time.localtime().tm_hour)
    if not slot:
        say("no slot at this hour")
        return 0
    if slot == "periodic":   # same job name as the laptop's trigger, which skips when it is queued: never twice
        name = time.strftime("%Y-%m-%d-02")
        queue_job("periodic-" + name, "#!/bin/bash\n$HOME/periodic.sh nightly %s\n" % name)
        return 0
    skip = state_dir() / ("tip-skip-%s-%s" % (time.strftime("%Y%m%d"), slot))   # one slot, by hand; its text says why
    waiting = sorted(p.name for p in queue_dir().glob("a-gate-tip-*.cmd"))
    why = "skipped by hand: " + skip.read_text().strip() if skip.exists() else \
        "%s is still queued or running" % waiting[0] if waiting else too_soon(Store())
    if why:
        say("no %s gate: %s" % (slot, why))
        return 0
    queue_job("a-gate-tip-%s-%s" % (time.strftime("%Y%m%d"), slot),
              JOB % (Path(__file__).resolve(), " --day" if slot == "day" else ""))
    return 0


def config_text(number: int, good: int, base: str, base_tree: str, head: str, wt: Path, floors: dict, day: bool) -> str:
    """The batch config of a tip run: one member, develop's tip, on the last green base."""
    skip = "stages_skip = %s\n" % json.dumps(list(DAY_SKIP)) if day else ""
    return ('number = %d\nprevious = %d\ntier = "full"\nbase = "%s"\nbase_tree = "%s"\nworktree = "%s"\n'
            'gate0_warnings = 36\nrenderer_warnings = 0\nrw_set = "smoke"\nrs_pair = "never"\n%s\n[floors]\n%s\n'
            '[[member]]\npr = 0\ntip = true\nhead = "%s"\ntier = "full"\nmovers = "toward-chrome"\n'
            'build = ["rustkit-engine", "parity-capture"]\n'
            % (number, good, base, base_tree, wt, skip, "".join("%s = %d\n" % kv for kv in floors.items()), head))


def counts(times: str) -> dict:
    """{suite: tests passed} from a run's `count X: N (floor M)` lines, the last one of each."""
    return {k: int(n) for k, n in re.findall(r"^\s*count (\w+): (\d+) \(floor", times, re.M)}


def suite_crates() -> dict:
    return {n: re.search(r"-p (\S+)", a).group(1) for n, a, _ in stages.SUITES}


def landings(wt, base: str, head: str, paths=()) -> list[str]:
    """The first-parent landings of base..head, as `#PR title`; with paths, only those that touch them."""
    out = []
    for line in git(wt, "log", "--first-parent", "-m", "--format=%s%x1f%b%x1e", "%s..%s" % (base, head),
                    *(["--", *paths] if paths else [])).split("\x1e"):
        subj, _, body = line.strip().partition("\x1f")
        m = re.search(r"#(\d+)", subj)
        if m:
            out.append("#%s %s" % (m.group(1), (body.strip().splitlines() or [subj])[0][:80]))
    return out


def last_run_text(times: str) -> str:
    """times.txt from its last GATE START (a resumed run appends)."""
    i = times.rfind("GATE START")
    return times[i:] if i >= 0 else times


def alone(wt, run: Path, suite: str, tests: list[str], store) -> dict:
    """{test: True when it passes alone, once}: a test that fails only in the full suite is a flake or an order bug."""
    import flaky
    args = next(a for n, a, _ in stages.SUITES if n == suite)
    env = {**os.environ, "CARGO_TARGET_DIR": str(wt / "target"), "CARGO_BUILD_JOBS": str(store.cargo_jobs)}
    out = {}
    for t in tests[:20]:
        log = run / "logs" / ("alone-%s-%s.log" % (suite, re.sub(r"\W+", "_", t)[-80:]))
        with open(log, "w") as f:
            rc = subprocess.run([str(store.cargo), *flaky.flags_only(args).split(), "--", "--exact", t], cwd=str(wt), env=env,
                                stdout=f, stderr=subprocess.STDOUT, timeout=1800).returncode
        out[t] = rc == 0 and parse.named_ok(log.read_text(errors="replace"), t)
    return out


def report(run: Path, wt, info: dict, solo: dict) -> str:
    times = last_run_text((run / "times.txt").read_text())
    red = json.loads((run / "state.json").read_text()).get("red", []) if (run / "state.json").exists() else []
    done = "GATE DONE" in times
    lines = ["# Tip gate %d: %s" % (info["number"], "GREEN" if done else "RED"), "",
             "develop %s against %s (bank %d), %d landings, %s set, %d min" % (
                 info["head"][:9], info["base"][:9], info["good"], len(info["landings"]), "day" if info["day"] else "night",
                 info["wall_s"] // 60), ""]
    if not done and not red:
        lines += ["The gate stopped before its stages ran:", ""] + \
                 ["- " + l.strip()[:300] for l in times.splitlines() if re.search(r"STOP|PREFLIGHT:", l)] + [""]
    crates = suite_crates()
    for name in red:
        lines.append("## RED %s" % name)
        log = run / "logs" / (name + ".log")
        failed = parse.failed_tests(log.read_text(errors="replace")) if log.exists() else []
        for t in failed:
            lines.append("- %s%s" % (t, "" if t not in solo.get(name, {}) else
                                     " (passes alone)" if solo[name][t] else " (fails alone too)"))
        lines += ["- " + l.strip()[:300] for l in times.splitlines()
                  if re.search(r"\bRED %s\b.*mover|\bRED (rw\d|A/B)|BELOW THE FLOOR|HELD" % re.escape(name), l)
                  and (name in l or name in ("ab", "realwindow", "counts"))]
        if name in crates:
            got = landings(wt, info["base"], info["head"], ["crates/" + crates[name]])
            lines.append("- landings that touch crates/%s: %s" % (crates[name], "; ".join(got) or "none"))
        lines.append("")
    judge = [l.strip()[:300] for l in times.splitlines() if "NOTE-JUDGE" in l]
    if judge:
        lines += ["## To judge by hand", ""] + ["- " + l for l in judge] + [""]
    lines += ["## Landings", ""] + ["- " + l for l in info["landings"]] + ["", "Run dir: %s" % run.name, ""]
    return "\n".join(lines)


def post_status(sha: str, ok: bool, desc: str) -> None:
    r = subprocess.run(["gh", "api", "-X", "POST", "repos/%s/statuses/%s" % (REPO_SLUG, sha), "-f", "context=tip-gate",
                        "-f", "state=" + ("success" if ok else "failure"), "-f", "description=" + desc[:140]],
                       capture_output=True, text=True, timeout=60)
    say("status tip-gate on %s: %s%s" % (sha[:9], desc[:140], "" if r.returncode == 0 else " (NOT POSTED: %s)" % r.stderr.strip()[:120]))


def dir_gb(p: Path) -> int:
    out = subprocess.run(["du", "-sk", str(p)], capture_output=True, text=True).stdout.split()
    return int(out[0]) >> 20 if out else 0


def run(day: bool, post: bool) -> int:
    store, wt = Store(), checkout()
    sp = store.root / "tip.json"
    st = json.loads(sp.read_text())
    git(wt, "fetch", "-q", "origin", "develop")
    head = git(wt, "rev-parse", "FETCH_HEAD")
    if head == st.get("last_sha"):
        say("skipped: develop has not moved since %s was gated" % head[:9])
        return 0
    target = wt / "target"
    if target.is_dir() and dir_gb(target) > TARGET_MAX_GB:
        say("target over %d GB: dropped, this run builds from cold" % TARGET_MAX_GB)
        shutil.rmtree(target)
    free = shutil.disk_usage(wt).free >> 30
    if free < DISK_FLOOR_GB:
        say("NOT RUN: %d GB free, needs %d" % (free, DISK_FLOOR_GB))
        return 1
    number = int(time.strftime("%y%m%d%H"))
    good, base = st["good"], st["good_sha"]
    rd = store.run_dir(number)
    if rd.exists():
        say("NOT RUN: %s exists" % rd.name)
        return 1
    git(wt, "checkout", "-q", "--detach", base)
    prev = store.run_dir(good) / "times.txt"
    cfg = store.config(number)
    cfg.write_text(config_text(number, good, base, git(wt, "rev-parse", base + "^{tree}"), head, wt,
                               counts(prev.read_text()) if prev.exists() else {}, day))
    info = {"number": number, "good": good, "base": base, "head": head, "day": day, "landings": landings(wt, base, head)}
    say("tip %s against %s (bank %d): %d landings" % (head[:9], base[:9], good, len(info["landings"])))
    t0 = time.time()
    gate = [sys.executable, str(HERE / "gate.py")]
    rc = subprocess.run(gate + ["run", str(number), "--offline", "--lanes", "--keep-going"]).returncode
    info["wall_s"] = int(time.time() - t0)
    red = json.loads((rd / "state.json").read_text()).get("red", []) if (rd / "state.json").exists() else []
    solo = {}
    for name in red:
        log = rd / "logs" / (name + ".log")
        failed = parse.failed_tests(log.read_text(errors="replace")) if name in suite_crates() and log.exists() else []
        if failed:
            solo[name] = alone(wt, rd, name, failed, store)
    (rd / "tip.json").write_text(json.dumps({**info, "solo": solo}, indent=1))
    text = report(rd, wt, info, solo)
    (rd / "report.md").write_text(text)
    latest = state_dir() / "tip-latest.md"
    latest.write_text(text)
    print(text)
    if rc == 0 and subprocess.run(gate + ["bank", str(number), "--offline"]).returncode == 0:
        st.update(good=number, good_sha=head)
    ran = rc == 0 or bool(red)
    if ran:   # a run that stopped before its stages (a build error, a dirty checkout) is tried again next time
        st["last_sha"] = head
    sp.write_text(json.dumps(st, indent=1))
    if post:
        post_status(head, rc == 0, "GREEN against %s" % base[:9] if rc == 0 else "RED: %s" % (", ".join(red) or "stopped before the stages"))
    prune_runs(store, keep=(number, st["good"]))
    return rc


def prune_runs(store, keep) -> None:
    runs = sorted(int(p.name[5:]) for p in (store.root / "runs").glob("batch*") if p.name[5:].isdigit() and int(p.name[5:]) >= FIRST_TIP)
    for n in runs[:-KEEP_RUNS]:
        if n not in keep:
            shutil.rmtree(store.run_dir(n))
            say("removed run %d" % n)


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("poll")
    p.add_argument("--slot", choices=sorted(set(SLOTS.values())))
    r = sub.add_parser("run")
    r.add_argument("--day", action="store_true", help="without the campaign and the UI board")
    r.add_argument("--no-post", action="store_true")
    sub.add_parser("report").add_argument("run_dir")
    a = ap.parse_args(argv)
    if a.cmd == "poll":
        return poll(a.slot)
    if a.cmd == "report":
        rd = Path(a.run_dir)
        d = json.loads((rd / "tip.json").read_text())
        print(report(rd, checkout(), d, d["solo"]))
        return 0
    return run(a.day, not a.no_post)


if __name__ == "__main__":
    sys.exit(main())
