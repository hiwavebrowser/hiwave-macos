#!/usr/bin/env python3
"""The gate on develop's tip: PRs land one by one, so nothing else runs the full gate over what landed together.

    tip.py poll              launchd (tip.plist), every ten minutes: queue the run that is due (SLOTS), or one while the machine is idle; --slot NAME forces one
    tip.py run [--day]       the job: gate the tip against the last accepted base, every stage, a red one included;
                             write the report and post the `tip-gate` status
    tip.py accept N --by URL a person has judged run N's findings (URL: the GitHub comment that says so): bank it as the base
    tip.py window SLOT       after the 02:00 nightly: post its full real-window result as the `nightly-window` status
    tip.py accept-window SLOT --by URL   take that night's smaller set of checks as the new floor
    tip.py report RUN_DIR    print a run's report again

A failed test of a suite runs again by itself (flaky.py): passes every time, the suite is green and the status says so.
Results: GREEN (nothing moved: banked, the next base), NEEDS JUDGING (a finding a person must read: never `success`, never
banked until `accept`), RED, NOT FINISHED (a stage did not run or the real window was in use: tried again next slot).
<store>/tip.json: {"good": bank number, "good_sha": the develop commit it banked, "last": {"night": sha, "day": sha}}, the
last commit each set finished on: the night set covers the day's, never the other way round. A run's number is yymmddhh, so its config, run dir and
bank sit beside the batches'. The checkout is $GATE_ARTIFACT_DIR/tipgate-wt with its own target (docs/GATES.md).
"""
from __future__ import annotations

import argparse
import fcntl
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import time
import tomllib
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import config  # noqa: E402
import flaky  # noqa: E402
import limits  # noqa: E402
import parse  # noqa: E402
import runner  # noqa: E402
import stages  # noqa: E402
from store import Store  # noqa: E402

REPO_SLUG = "hiwavebrowser/hiwave-macos"
# day: without the campaign and the UI board. periodic: the stress nightly and the full real window x2, about 3 h. A line more is a run more.
SLOTS = {
    "05:00": "day",   # behind the nightly
    "09:00": "day",
    "13:00": "day",
    "17:00": "day",
    "21:00": "night",
    "01:50": "periodic",
}
DUE_S = 3600               # a slot is still queued this long after its time (the polls come every ten minutes)
LATE_S = 3600              # not started by then: the status says so
ALONE_S = 90 * 60          # so long a run waits for the builds that ran when it came up; then it is not run, never beside one
IDLE_AHEAD_S, IDLE_GAP_S = 90 * 60, 3600   # a run between the slots: no fixed one sooner, and the last one ended so long ago
NIGHT_FROM, NIGHT_TO = "23:30", "05:00"    # none from here until the nightly has ended
TARGET_MAX_GB = 60         # past this the target is dropped and built again
KEEP_RUNS = 8              # tip run dirs kept; one is ~2 GB
FIRST_TIP = 20000000       # numbers from here up are tip runs, below are batches
DAY_SKIP = ("campaign", "board")   # they caught nothing in four weeks: once a night is enough
FRONT = 946702800          # 2000-01-01: the date that puts a job at the front of the serial queue
# A step runs in a process group of its own, and a stop of the job (its shell's pid) goes to that group: a shell alone would end
# at once and leave the gate and its builds running, with the lanes open again. The next step does not start then.
STEP = """stopped=""
trap 'stopped=143' TERM INT HUP
step() {   # look once a second, never one long `wait`: a signal that comes just before `wait` sleeps is seen only when it ends
  local S rc told="" t0=$SECONDS
  [ -z "$stopped" ] || return 143
  set -m; "$@" & S=$!; set +m
  while kill -0 "$S" 2>/dev/null; do
    # not in its first second: a process that is only being started can lose the signal
    if [ -n "$stopped" ] && [ -z "$told" ] && [ $((SECONDS - t0)) -ge 2 ]; then kill -TERM -- "-$S" 2>/dev/null; told=1; fi
    sleep 1 & wait $!
  done
  wait "$S"; rc=$?; return "$rc"
}
"""
JOB = """#!/bin/bash
# develop's tip through the full gate (queued by scripts/gate/tip.py). a-gate*: lane jobs wait while it runs.
export PATH=$HOME/.venvs/gate/bin:/opt/homebrew/bin:/opt/homebrew/opt/rustup/bin:$PATH
export GIT_TERMINAL_PROMPT=0 GIT_ASKPASS=/usr/bin/false CARGO_INCREMENTAL=0
""" + STEP + """step python "%s" run%s; rc=$?
[ $rc -ge 128 ] || step bash "%s" after-tip   # the timed jobs that wait: the lanes are still closed here (20 min at most)
[ $rc -ne 1 ] || step python "%s"   # a red test: which merge (45 min at most)
exit "${stopped:-$rc}"
"""
PERIODIC = """#!/bin/bash
# the 02:00 nightly in clones of its own, then its real-window result to GitHub (queued by scripts/gate/tip.py)
# It goes before every waiting job. A first measurement not begun by 03:00 is "not measured"; none begins after 06:00.
export GATE_TIMED_FIRST_BY=%d GATE_TIMED_LAST_BY=%d
A=${GATE_ARTIFACT_DIR:-$HOME/repos/gate-state/artifacts}
[ -d "$A/periodic-repo" ] && export PER_REPO="$A/periodic-repo" PER_W="$A/periodic-wt"
""" + STEP + """step $HOME/periodic.sh nightly %s; rc=$?
export PATH=$HOME/.venvs/gate/bin:/opt/homebrew/bin:$PATH
[ $rc -ge 128 ] || step python "%s" window %s
exit "${stopped:-$rc}"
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


def queue_job(name: str, body: str, first: bool = False) -> bool:
    """Put a job in the serial queue unless one of that name is there or already ran. first: before every waiting job (the
    runner goes by date, and lets nothing past a routine job that looks older than its age cap)."""
    q = queue_dir()
    if (q / (name + ".cmd")).exists() or (q / "done" / (name + ".log")).exists():
        say("%s is queued or ran already" % name)
        return False
    tmp = q / (name + ".cmd.tmp")
    tmp.write_text(body)
    if first:
        os.utime(tmp, (FRONT, FRONT))
    tmp.rename(q / (name + ".cmd"))
    say("queued %s" % name)
    return True


def last_end(store) -> float:
    """When the last tip run ended, a red or unfinished one included; 0 when there is none."""
    return max((p.stat().st_mtime for p in (store.root / "runs").glob("batch*/tip.json")), default=0.0)


def slot_times(now: float) -> list[tuple[float, str]]:
    """[(when, kind)] of SLOTS yesterday, today and tomorrow, in order."""
    days = [time.strftime("%Y-%m-%d ", time.localtime(now + d * 86400)) for d in (-1, 0, 1)]
    return sorted((time.mktime(time.strptime(day + hm, "%Y-%m-%d %H:%M")), kind) for day in days for hm, kind in SLOTS.items())


def soon(minutes: int, now: float | None = None) -> bool:
    """A fixed run is due within so many minutes."""
    now = time.time() if now is None else now
    return any(0 <= t - now < minutes * 60 for t, _ in slot_times(now))


def tip_head() -> str | None:
    """develop's commit on GitHub, None when it cannot be asked."""
    try:
        return git(checkout(), "ls-remote", "origin", "refs/heads/develop").split()[0]
    except (RuntimeError, IndexError):
        return None


def base_state(store) -> dict:
    try:
        return json.loads((store.root / "tip.json").read_text())
    except (OSError, ValueError):
        return {}


def job_of(at: float, kind: str) -> str:
    return "a-gate-tip-%s-%s" % (time.strftime("%Y%m%d-%H%M", time.localtime(at)), kind)


def skipped_by_hand(at: float, kind: str) -> str | None:
    """`tip-skip-<yyyymmdd>-<kind or HHMM>`: a slot left out by hand; the file's text says why."""
    day, hm = time.strftime("%Y%m%d %H%M", time.localtime(at)).split()
    for f in (state_dir() / ("tip-skip-%s-%s" % (day, k)) for k in (kind, hm)):
        if f.exists():
            return "skipped by hand: " + f.read_text().strip()
    return None


def gate_job(kind: str) -> str:
    args = "" if kind == "night" else " --day" + (" --idle" if kind == "idle" else "")
    return JOB % (Path(__file__).resolve(), args, HERE / "timed_queue.sh", HERE / "tip_search.py")


def poll(slot: str | None, now: float | None = None) -> int:
    """Every ten minutes (tip.plist): queue the slot that came up in the last hour, say when a queued one does not start, and
    start a run between the slots when the machine has nothing to build. `slot`: that kind, now."""
    now = now or time.time()
    if slot:
        queue_slot(now, slot, tip_head())
        return 0
    head = tip_head()
    for at, kind in slot_times(now):
        if 0 <= now - at < DUE_S:
            queue_slot(at, kind, head)
    say_late(now, head)
    if why := not_idle(now, head):
        say("no idle run: %s" % why)
    else:
        queue_job(job_of(now, "idle"), gate_job("idle"))   # behind what waits in the serial queue, and it looks again before it starts
    return 0


def queue_slot(at: float, kind: str, head: str | None) -> None:
    if kind == "periodic":   # same job name as the laptop's trigger, which skips when it is queued: never twice
        name = time.strftime("%Y-%m-%d-02", time.localtime(at))
        by = [int(time.mktime(time.strptime(name[:10] + h, "%Y-%m-%d %H:%M"))) for h in (" 03:00", " 06:00")]
        queue_job("periodic-" + name, PERIODIC % (*by, name, Path(__file__).resolve(), name), first=True)
        return
    waiting = sorted(p.name for p in queue_dir().glob("a-gate-tip-*.cmd") if p.name.endswith("-night.cmd") or (kind == "day" and p.name.endswith("-day.cmd")))
    why = skipped_by_hand(at, kind) or \
        ("%s is still queued or running" % waiting[0] if waiting and waiting[0] != job_of(at, kind) + ".cmd" else
         "develop has not moved since %s was gated" % head[:9] if head and not owed(base_state(Store()), head, kind == "day") else None)
    if why:
        say("no %s gate: %s" % (kind, why))
        (state_dir() / "tip-not-queued").write_text("%s %s" % (job_of(at, kind), why))   # for say_late, an hour later
        return
    queue_job(job_of(at, kind), gate_job(kind), first=True)


def may_build(script: str) -> bool:
    """As `builds` in aftermath_lanes.sh: every job, unless it says `# no-build` and no line calls a compiler."""
    code = "\n".join(l for l in script.splitlines() if not l.lstrip().startswith("#"))
    return not re.search(r"^# no-build(?![\w-])", script, re.M) or bool(COMPILES.search(code))


COMPILES = re.compile(r"(?:^|[^\w.-])(?:cargo|rustc|xcodebuild)(?=[\s\"',]|$)", re.M)
FULL_CHECK = re.compile(r"smk-(?:pr|g)\d|smoke\w+-[0-9a-f]{8}-")   # a pull request's or a group's, its shards and window phase
TIMED = re.compile(r"gate_timed_begin|quiet\.sh")


def working(waiting: bool) -> list[str]:
    """The full checks, builds and timed jobs that run, with `waiting` also those that wait."""
    q, got = queue_dir(), []
    for d, lane in ((q / "lanes/running", True), *(((q / "lanes", True), (q, False)) if waiting else ())):
        for f in sorted(d.glob("*.cmd")):
            try:
                text = f.read_text(errors="replace")
            except OSError:   # it just ended
                continue
            busy = may_build(text) if lane else bool(COMPILES.search(text) or TIMED.search(text) or f.name.startswith(("periodic-", "c2x-")))
            if not waiting and f.with_suffix(".beside").exists():   # it was let in while this run waited (beside_full in aftermath_lanes.sh)
                continue
            if not f.name.startswith("a-gate-tip-") and (busy or FULL_CHECK.match(f.name)):
                got.append(f.stem)
    return got


def not_idle(now: float, head: str | None, queued: bool = False) -> str | None:
    """Why no run starts between the slots, None when one may. `queued`: asked by that run itself, when its turn comes."""
    hm, store = time.strftime("%H:%M", time.localtime(now)), Store()
    if hm >= NIGHT_FROM:
        return "the nightly comes first"
    if hm < NIGHT_TO:
        log = queue_dir() / "done" / time.strftime("periodic-%Y-%m-%d-02.log", time.localtime(now))
        if not (log.exists() and re.search(r"^EXIT ", log.read_text(errors="replace"), re.M)):
            return "the nightly has not ended"
    if any(0 <= now - at < DUE_S for at, _ in slot_times(now)):   # it had its turn, or was skipped by hand
        return "a fixed run was due within the hour"
    ahead = min(at for at, kind in slot_times(now) if at > now and kind != "periodic") - now
    if ahead <= IDLE_AHEAD_S:
        return "a fixed run is %d min away" % (ahead // 60)
    if now - last_end(store) < IDLE_GAP_S:
        return "the last run ended %d min ago" % ((now - last_end(store)) // 60)
    st = base_state(store)
    if not head or head == st.get("tried") or not owed(st, head, True):
        return "develop has not moved" if head else "GitHub does not answer"
    if not queued and any(queue_dir().glob("a-gate-tip-*.cmd")):
        return "one is queued or runs"
    busy = working(waiting=True)
    return "%s and %d more run or wait" % (busy[0], len(busy) - 1) if busy else None


def say_late(now: float, head: str | None) -> None:
    """A fixed run that has not started LATE_S after its time shows on develop's commit with the reason, once per reason."""
    q, store = queue_dir(), Store()
    for at, kind in slot_times(now):
        if kind == "periodic" or not LATE_S <= now - at < 4 * 3600 or not head or skipped_by_hand(at, kind) or not owed(base_state(store), head, kind == "day"):
            continue
        name = job_of(at, kind)
        log = q / "done" / (name + ".log")
        text = log.read_text(errors="replace") if log.exists() else ""
        if re.search(r"^EXIT |\] tip \w+ against |\] skipped: ", text, re.M) or last_end(store) > at:
            continue
        waits = re.findall(r"\] waits for (.*)", text)
        runs = re.findall(r"\] run (\S+)", (q / "runner.log").read_text(errors="replace")) if (q / "runner.log").exists() else []
        held = state_dir() / "tip-not-queued"
        job, _, held_by = held.read_text().partition(" ") if held.exists() else ("", "", "")
        why = "waits for " + waits[-1] if waits else \
            "not queued: " + (held_by if job == name else "no poll at that time") if not (q / (name + ".cmd")).exists() else \
            "behind %s in the queue" % runs[-1] if runs else "the queue does not run"
        line, seen = "%s %s" % (name, why), state_dir() / "tip-late"
        if seen.exists() and seen.read_text() == line:
            continue
        seen.write_text(line)
        say("late: " + line)
        post_status(head, "error", "NOT STARTED: due at %s, %s" % (time.strftime("%H:%M", time.localtime(at)), why))


def wait_alone(limit_s: float | None = None, every_s: int = 30) -> list[str]:
    """The lanes start nothing while this job is queued or runs: wait for what still builds there. What still runs after `limit_s` is returned."""
    end, said = time.time() + (ALONE_S if limit_s is None else limit_s), None
    while busy := working(waiting=False):
        if time.time() >= end:
            break
        if busy != said:
            say("waits for %s" % ", ".join(busy))
            said = busy
        time.sleep(every_s)
    return busy


ACCEPTED = "scripts/gate/wpt_accepted.toml"


def accepted_values(wt: Path, head: str) -> list[dict]:
    """The WPT values a person accepted, from the commit under test: an entry comes in through a PR, never by hand on the machine."""
    if not git(wt, "ls-tree", "--name-only", head, ACCEPTED):
        return []
    out = tomllib.loads(git(wt, "show", "%s:%s" % (head, ACCEPTED))).get("value", [])
    keys, statuses = {"case", "from", "to", "merge", "why"}, {"from_status", "to_status"}
    for v in out:
        if set(v) not in (keys, keys | statuses) or not re.search(r"#issuecomment-\d+$", str(v["why"])) or v.get("from_status") == "PASS":
            raise RuntimeError("%s: an entry is {case, from, to, merge, why}, `why` the GitHub comment with the reason, and for a change of "
                               "status from_status (never PASS) and to_status: %s" % (ACCEPTED, v))
    return out


def move_words(v: dict) -> str:
    return "%s -> %s" % tuple(" ".join(str(v[k]) for k in (end + "_status", end) if k in v) for end in ("from", "to"))


def accepted_line(accepted) -> str:
    """The batch config's line for the entries of accepted_values, "" for none."""
    if not accepted:
        return ""
    return "accepted_moves = [%s]\n" % ", ".join("{case = %s, from = %s, to = %s, link = %s%s}" % (
        json.dumps(v["case"]), v["from"], v["to"], json.dumps(v["why"]),
        "".join(", %s = %s" % (k, json.dumps(v[k])) for k in ("from_status", "to_status") if k in v)) for v in accepted)


def config_text(number: int, good: int, base: str, base_tree: str, head: str, wt: Path, floors: dict, day: bool, accepted=()) -> str:
    """The batch config of a tip run: one member, develop's tip, on the last green base."""
    skip = "stages_skip = %s\n" % json.dumps(list(DAY_SKIP)) if day else ""
    skip += accepted_line(accepted)
    return ('number = %d\nprevious = %d\ntier = "full"\nbase = "%s"\nbase_tree = "%s"\nworktree = "%s"\n'
            'gate0_warnings = 36\nrenderer_warnings = 0\nrw_set = "smoke"\nrs_pair = "never"\n%s\n[floors]\n%s\n'
            '[[member]]\npr = 0\ntip = true\nhead = "%s"\ntier = "full"\nmovers = "toward-chrome"\n'
            'build = ["rustkit-engine", "parity-capture"]\n'
            % (number, good, base, base_tree, wt, skip, "".join("%s = %d\n" % kv for kv in floors.items()), head))


def counts(times: str) -> dict:
    """{suite: tests passed} from a run's `count X: N (floor M)` lines, the last one of each."""
    return {k: int(n) for k, n in re.findall(r"^\s*count (\w+): (\d+) \(floor", times, re.M)}


def suite_crates() -> dict:
    return {n: a.split()[2] for n, a, _ in stages.SUITES if a.startswith("test -p ")}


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


def again(run: Path, suite: str) -> dict:
    """{failed test: "3 of 5"}: how often it passed when the red suite's failed tests ran again by themselves (flaky.rerun_on_tip)."""
    try:
        d = json.loads((run / "logs" / (suite + ".again.json")).read_text())
    except (OSError, ValueError):
        return {}
    return {t: "%d of %d" % (n, d["runs"]) for t, n in d["passed"].items()}


RERUN = re.compile(r"\bRERUN (\S+): (\d+) failed, then passed (\d+) of \d+ runs by themselves \(load ([^)]*)\): (.*)")


def reruns(times: str) -> list[tuple[str, list[str], str, str]]:
    """[(suite, tests, runs each, load)] for the suites that are green only because their failed tests passed again."""
    return [(m[1], m[5].strip().split(", "), m[3], m[4]) for m in RERUN.finditer(times)]


def rerun_words(times: str) -> str:
    """For the status, behind the result; "" when nothing ran again."""
    got = reruns(times)
    n = sum(len(t) for _, t, _, _ in got)
    return "; %d test%s failed, then passed %s reruns (%s)" % (n, "s" * (n > 1), got[0][2], ", ".join(s for s, _, _, _ in got)) if got else ""


def judge_lines(times: str) -> list[str]:
    """What a batch leaves for a person to read before it lands. Nobody lands a tip, so any of these means no GREEN."""
    return [l.strip()[:300] for l in times.splitlines() if "NOTE-JUDGE" in l or "RULING IGNORED" in l]


def verdict(rc: int, times: str, red: list[str], not_run: list[str]) -> tuple[str, list[str], list[str]]:
    """(result, red stages, stages that did not run). A real window nobody could use did not run; it did not fail."""
    if "RED merge" in times and "STOP" in times:   # the tip does not build
        red = ["merge", *red]
    if re.search(r"HELD rw\d", times) and "realwindow" in red and "RED window tests" not in times:
        red, not_run = [r for r in red if r != "realwindow"], [*not_run, "realwindow"]
    if red:
        return "RED", red, not_run
    if not_run or rc:
        return "NOT FINISHED", red, not_run
    return ("NEEDS JUDGING" if judge_lines(times) else "GREEN"), red, not_run


def window_note(times: str, red: list[str]) -> str:
    """The words for a run whose window part judged nothing because a system window was in the way, or ""."""
    if not re.search(r"HELD rw\d+: held: window part not judged", times) or "realwindow" in red:
        return ""
    return "window part not judged: a system window covers the test area"


def log_text(run: Path, name: str) -> str:
    p = run / "logs" / (name + ".log")
    return p.read_text(errors="replace") if p.exists() else ""


def report(run: Path, wt, info: dict, solo: dict) -> str:
    times = last_run_text((run / "times.txt").read_text())
    red, not_run, done = info["red"], info["not_run"], info["result"] in ("GREEN", "NEEDS JUDGING")
    lines = ["# Tip gate %d: %s%s" % (info["number"], info["result"], " (report-only)" if info.get("report_only") else ""), "",
             "develop %s against %s (bank %d), %d landings, %s set, %d min" % (
                 info["head"][:9], info["base"][:9], info["good"], len(info["landings"]), "day" if info["day"] else "night",
                 info["wall_s"] // 60), ""]
    if info.get("judged_again"):
        lines += ["**Judged again** from its stored results with the accepted list of develop %s; nothing ran again. It was RED: %s." % (
            info["judged_again"][:9], ", ".join(info["was_red"])), ""]
    note = window_note(times, red)
    if not done and not red and not_run != ["realwindow"]:
        lines += ["The gate stopped before its stages ran:", ""] + \
                 ["- " + l.strip()[:300] for l in times.splitlines() if re.search(r"STOP|PREFLIGHT:", l)] + [""]
    if not_run:
        lines += ["**Did not run: %s.**" % ", ".join(not_run), ""]
        lines += ["- " + l.strip()[:300] for l in times.splitlines() if "realwindow" in not_run and re.search(r"HELD rw\d", l)] + [""]
    if note:
        lines += ["**%s.** %s" % (note[0].upper() + note[1:], "The reds below are of the other stages." if red else
                                  "Of the other stages, none is red." if not_run == ["realwindow"] else ""), ""]
    crates = suite_crates()
    for name in red:
        lines.append("## RED %s" % name)
        log = run / "logs" / (name + ".log")
        failed = parse.failed_tests(log.read_text(errors="replace")) if log.exists() else []
        for t in failed:
            lines.append("- %s%s" % (t, "" if t not in solo.get(name, {}) else
                                     " (passed %s runs by itself)" % solo[name][t]))
        lines += ["- " + l.strip()[:300] for l in times.splitlines()
                  if re.search(r"\bRED %s(\b.*mover|: no test in )|\bRED (rw\d|A/B|window tests)|BELOW THE FLOOR|NOT COUNTED|HELD" % re.escape(name), l)
                  and (name in l or name in ("ab", "realwindow", "counts"))]
        if name in crates:
            got = landings(wt, info["base"], info["head"], ["crates/" + crates[name]])
            lines.append("- landings that touch crates/%s: %s" % (crates[name], "; ".join(got) or "none"))
        lines.append("")
    for suite, tests, runs, load in reruns(times):
        lines += ["## Green by rerun: %s" % suite, "", "Failed in the whole suite (load %s), then passed %s runs by themselves on the same tree. Each is on the repair list:" % (load, runs), ""]
        lines += ["- %s: %s" % (t, panic) for t, panic in ((t, flaky.panic_of(log_text(run, suite), t)) for t in tests)] + [""]
    if "search" in info:
        import tip_search
        lines += ["## Which merge", ""] + ["- " + w for w in tip_search.words(info["search"]) + ([info["search_broke"]] if info.get("search_broke") else [])]
        lines += ["  - left: " + s for res in info["search"].values() for r in res.values() if len(r.get("left", ())) <= 12 for s in r.get("left", ())] + [""]
    if info.get("accepted"):
        used = accepted_used(run)
        lines += ["## Accepted WPT values", ""] + ["- %s: %s, merge #%s, %s: %s" % (v["case"], move_words(v), v["merge"], v["why"],
                  "used" if v["case"] in used else "not used by this run") for v in info["accepted"]] + [""]
    judge = judge_lines(times)
    if judge:
        lines += ["## To judge by hand", ""]
        if done:   # accept refuses any other run
            lines += ["Then `tip.py accept %d --by <the comment's URL>` makes this run the next base." % info["number"], ""]
        lines += ["- " + l for l in judge] + [""]
    lines += ["## Landings", ""] + ["- " + l for l in info["landings"]] + ["", "Run dir: %s" % run.name, ""]
    return "\n".join(lines)


def accepted_used(run: Path) -> list[str]:
    f = run / stages.ACCEPTED_FILE
    return [x["case"] for x in json.loads(f.read_text())["accepted"]] if f.exists() else []


def accepted_words(run: Path) -> str:
    n = len(accepted_used(run))
    return "; %d accepted WPT value%s used" % (n, "" if n == 1 else "s") if n else ""


STATES = {"GREEN": "success", "NEEDS JUDGING": "pending", "NOT FINISHED": "error", "RED": "failure"}


def post_status(sha: str, state: str, desc: str, context: str = "tip-gate") -> None:
    r = subprocess.run(["gh", "api", "-X", "POST", "repos/%s/statuses/%s" % (REPO_SLUG, sha), "-f", "context=" + context,
                        "-f", "state=" + state, "-f", "description=" + desc[:140]], capture_output=True, text=True, timeout=60)
    say("status %s on %s: %s %s%s" % (context, sha[:9], state, desc[:140], "" if r.returncode == 0 else " (NOT POSTED: %s)" % r.stderr.strip()[:120]))


def dir_gb(p: Path) -> int:
    out = subprocess.run(["du", "-sk", str(p)], capture_output=True, text=True).stdout.split()
    return int(out[0]) >> 20 if out else 0


def run_gate(cmd: list[str], grace_s: float = 30) -> int:
    """The gate in a process group of its own, stopped with this process: a stop of the job alone once left gate.py
    building in the checkout (2026-12-21)."""
    def stop(signum, _frame):
        raise SystemExit(128 + signum)
    old = signal.signal(signal.SIGTERM, stop)
    p = subprocess.Popen(cmd, start_new_session=True)
    try:
        return p.wait()
    finally:
        if p.poll() is None:
            os.killpg(p.pid, signal.SIGTERM)   # gate.py stops its lanes' own groups itself (lanes.py on_signal)
            try:
                p.wait(grace_s)
            except subprocess.TimeoutExpired:
                os.killpg(p.pid, signal.SIGKILL)
        signal.signal(signal.SIGTERM, old)


def bank(store, st: dict, number: int, head: str) -> bool:
    if subprocess.run([sys.executable, str(HERE / "gate.py"), "bank", str(number), "--offline"]).returncode:
        return False
    st.update(good=number, good_sha=head)
    return True


def owed(st: dict, head: str, day: bool) -> bool:
    """Whether this set still has to run on `head`: a night run covers the day set, a day run does not cover the night's."""
    last = st.get("last") or {}
    return head not in ((last.get("night"), last.get("day")) if day else (last.get("night"),))


def run(day: bool, post: bool, idle: bool = False) -> int:
    """One run at a time; whatever goes wrong still leaves a report and an `error` status."""
    with open(state_dir() / "tip.lock", "w") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            say("NOT RUN: another tip run holds the checkout")
            return 1
        at = {}
        try:
            return run_locked(day, post, at, idle)
        except Exception as e:  # noqa: BLE001
            text = "# Tip gate: NOT FINISHED\n\n%s: %s\n" % (type(e).__name__, str(e)[:400])
            print(text)
            (state_dir() / "tip-latest.md").write_text(text)
            if post and at.get("head"):
                post_status(at["head"], "error", "NOT FINISHED: %s in the gate tool" % type(e).__name__)
            return 1


def run_locked(day: bool, post: bool, at: dict, idle: bool = False) -> int:
    store, wt = Store(), checkout()
    sp = store.root / "tip.json"
    if idle and (why := not_idle(time.time(), tip_head(), queued=True)):   # it may have waited in the queue for hours
        say("skipped: no longer idle: %s" % why)
        return 0
    if busy := wait_alone():
        why = "NOT RUN: %s still ran after %d min" % (", ".join(busy[:3]), ALONE_S // 60)
        say(why)
        if post and (sha := tip_head()):
            post_status(sha, "error", why)
        return 3
    git(wt, "fetch", "-q", "origin", "develop")
    head = at["head"] = git(wt, "rev-parse", "FETCH_HEAD")
    st = json.loads(sp.read_text())
    if not owed(st, head, day):
        say("skipped: develop has not moved since %s was gated" % head[:9])
        return 0
    st["tried"] = head   # no idle run on it again, however this one ends
    sp.write_text(json.dumps(st, indent=1))
    target = wt / "target"
    if target.is_dir() and dir_gb(target) > TARGET_MAX_GB:
        say("target over %d GB: dropped, this run builds from cold" % TARGET_MAX_GB)
        shutil.rmtree(target)
    free = shutil.disk_usage(wt).free >> 30
    floor = limits.get("DISK_GATE_MIN_GB")
    if free < floor:
        raise RuntimeError("%d GB free, needs %d" % (free, floor))
    number = int(time.strftime("%y%m%d%H"))
    good, base = st["good"], st["good_sha"]
    rd = store.run_dir(number)
    if rd.exists():
        raise RuntimeError("%s exists" % rd.name)
    floors = counts((store.run_dir(good) / "times.txt").read_text())
    if not floors:   # without them the counts stage has nothing to check and passes
        raise RuntimeError("no test counts in the base run %d" % good)
    git(wt, "checkout", "-q", "--detach", base)
    cfg, accepted = store.config(number), accepted_values(wt, head)
    cfg.write_text(config_text(number, good, base, git(wt, "rev-parse", base + "^{tree}"), head, wt, floors, day, accepted))
    hold = state_dir() / ("tip-report-only-" + time.strftime("%Y%m%d"))   # by hand: this day's runs set no base
    info = {"number": number, "good": good, "base": base, "head": head, "day": day, "landings": landings(wt, base, head),
            "report_only": hold.exists(), "accepted": accepted}
    say("tip %s against %s (bank %d): %d landings" % (head[:9], base[:9], good, len(info["landings"])))
    flaky.note_run(store.root, number)
    t0 = time.time()
    rc = run_gate([sys.executable, str(HERE / "gate.py"), "run", str(number), "--offline", "--lanes", "--keep-going"])
    info["wall_s"] = int(time.time() - t0)
    times = last_run_text((rd / "times.txt").read_text())
    state = json.loads((rd / "state.json").read_text()) if (rd / "state.json").exists() else {}
    red = state.get("red", [])
    not_run = [n for n, _, _ in stages.stages(config.load(cfg)) if n not in state.get("done", []) and n not in red]
    info["result"], info["red"], info["not_run"] = verdict(rc, times, red, not_run)
    solo = {name: again(rd, name) for name in info["red"]}
    (rd / "tip.json").write_text(json.dumps({**info, "solo": solo}, indent=1))
    text = report(rd, wt, info, solo)
    (rd / "report.md").write_text(text)
    (state_dir() / "tip-latest.md").write_text(text)
    print(text)
    if info["result"] == "GREEN" and not info["report_only"]:
        bank(store, st, number, head)
    if not info["not_run"] and "NO TESTS ran" not in times:   # an unfinished run is owed again, and so is one with a suite that ran nothing
        st.setdefault("last", {})["day" if day else "night"] = head
    sp.write_text(json.dumps(st, indent=1))
    if post:
        n = len(judge_lines(times))
        desc = {"RED": "RED: " + ", ".join(info["red"]), "GREEN": "GREEN against " + base[:9], "NEEDS JUDGING": "NEEDS JUDGING: %d finding(s) for a person" % n,
                "NOT FINISHED": "NOT FINISHED: " + ", ".join(info["not_run"] or ["stopped"])}[info["result"]]
        if note := window_note(times, info["red"]):
            desc = "%s; %s" % ("RED: " + ", ".join(info["red"]) if info["red"] else "NOT FINISHED, no red", note)
        desc += rerun_words(times) + accepted_words(rd)
        state_ = STATES[info["result"]] if not (info["report_only"] and info["result"] == "GREEN") else "pending"
        post_status(head, state_, ("report-only, " if info["report_only"] else "") + desc)
    prune_runs(store, keep=(number, st["good"]))
    return 0 if info["result"] == "GREEN" else 1


APPROVAL = re.compile(r"^https://github\.com/%s/(pull|issues|commit)/\S+#\S+$" % REPO_SLUG)


def accept(number: int, by: str) -> int:
    """A person judged a run that only had findings to judge: bank it. RED or unfinished runs are never accepted."""
    store = Store()
    sp, rd = store.root / "tip.json", store.run_dir(number)
    st, info = json.loads(sp.read_text()), json.loads((rd / "tip.json").read_text())
    if not APPROVAL.match(by):
        say("--by must be the GitHub comment that judges the findings")
        return 2
    if info["result"] not in ("NEEDS JUDGING", "GREEN") or number <= st["good"]:
        say("not accepted: run %d is %s, the base is %d" % (number, info["result"], st["good"]))
        return 1
    if not bank(store, st, number, info["head"]):
        return 1
    st["accepted"] = {"number": number, "by": by}
    sp.write_text(json.dumps(st, indent=1))
    post_status(info["head"], "success", "judged and accepted: " + by)
    return 0


def judge(number: int, post: bool = True) -> int:
    """A finished run that is red only because WPT values moved, read again with the accepted list of develop as it is now: no
    test runs. Every move has its entry: the run is what it would have been with that list, and `accept` treats it as any other.
    Anything else: nothing is written."""
    with open(state_dir() / "tip.lock", "w") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            say("NOT JUDGED: a tip run holds the checkout")
            return 1
        return judge_locked(number, post)


def judge_locked(number: int, post: bool) -> int:
    store, wt = Store(), checkout()
    rd, cfg = store.run_dir(number), store.config(number)
    info, good = json.loads((rd / "tip.json").read_text()), json.loads((store.root / "tip.json").read_text())["good"]
    if info["red"] != ["wpt"] or info["not_run"] or info["good"] != good or "RED wpt: a case moved away" not in last_run_text((rd / "times.txt").read_text()):
        say("not judged: only a finished run against the present base %d, red for moved WPT values alone (run %d is %s, red %s, did not run %s, base %d)"
            % (good, number, info["result"], info["red"], info["not_run"], info["good"]))
        return 1
    git(wt, "fetch", "-q", "origin", "develop")
    sha = git(wt, "rev-parse", "FETCH_HEAD")
    accepted = accepted_values(wt, sha)
    text = re.sub(r"^accepted_moves = .*\n", "", cfg.read_text(), flags=re.M).replace("\n[floors]\n", accepted_line(accepted) + "\n[floors]\n", 1)
    ctx = runner.Ctx(config.parse(text, cfg), store, rd)
    g = stages.wpt_compare(ctx)
    if g["bad"]:
        say("still RED wpt with the accepted list of %s: away %s; missing %s; new %s" % (sha[:9], [x[0] for x in g["away"]], g["missing"], g["new"]))
        return 1
    ctx.log("JUDGED AGAIN wpt with the accepted list of develop %s; nothing ran again" % sha)
    if not stages.wpt_verdict(ctx):
        return 1
    cfg.write_text(text)
    st = ctx.state()
    st.update(red=[], config=ctx.batch.digest)
    ctx.mark_done(st, "wpt")
    times = last_run_text((rd / "times.txt").read_text())
    info.update(accepted=accepted, judged_again=sha, was_red=info["red"])
    info["result"], info["red"], info["not_run"] = verdict(0, times, [], [])
    (rd / "tip.json").write_text(json.dumps(info, indent=1))
    text = report(rd, wt, info, info["solo"])
    (rd / "report.md").write_text(text)
    latest = state_dir() / "tip-latest.md"
    if latest.exists() and latest.read_text().startswith("# Tip gate %d:" % number):
        latest.write_text(text)
    say("run %d: %s; `tip.py accept %d --by <the comment's URL>` makes it the next base" % (number, info["result"], number))
    if post:
        post_status(info["head"], STATES[info["result"]], "%s, WPT judged again with develop %s%s" % (info["result"], sha[:9], accepted_words(rd)))
    return 0


def window_result(slot_dir: Path, floor: list[str] | None) -> tuple[str, str, list[str]]:
    """(GitHub state, description, check names) of the 02:00 nightly's two full real-window passes. A pass counts when its
    seat was awake and everything ran; every FAIL with no known blocker is a failure; checks gone since the last accepted
    night need a person (605 assertions became 596 on 2026-12-21 when #2102 removed the WebKit window's)."""
    names, fails, notes = set(), [], []
    for k in (1, 2):
        try:
            d = json.loads((slot_dir / ("rw%d" % k) / "result.json").read_text())
        except (OSError, ValueError):
            return "error", "pass %d left no result" % k, []
        seat, tally = d.get("seat") or {}, d.get("tally") or {}
        if seat.get("display_asleep") is not False or seat.get("screen_locked") is not False or tally.get("NOT RUN"):
            return "error", "pass %d is not valid (display asleep, locked, or %s checks not run)" % (k, tally.get("NOT RUN")), []
        rows = d.get("assertions") or []
        names |= {"%s: %s" % (a.get("check"), a.get("name")) for a in rows if a.get("status") in ("PASS", "FAIL")}
        fails += ["%s: %s" % (a.get("check"), a.get("name")) for a in rows if a.get("status") == "FAIL" and not a.get("blocked_by")]
        notes.append("%s/%s" % (tally.get("PASS"), sum(tally.get(t) or 0 for t in ("PASS", "FAIL"))))
    head = "full real window x2: %s" % ", ".join(notes)
    if fails:
        return "failure", "%s; FAIL %s" % (head, "; ".join(sorted(set(fails)))), sorted(names)
    gone = sorted(set(floor or []) - names)
    if gone:
        return "pending", "%s; NEEDS JUDGING: %d checks gone: %s" % (head, len(gone), "; ".join(gone)), sorted(names)
    return "success", head, sorted(names)


def window(slot: str, by: str | None = None) -> int:
    store, d = Store(), Path(os.environ.get("PER_HOME", Path.home())) / "periodic" / slot
    fp = store.root / "window-floor.json"
    try:
        sha = json.loads((d / "summary.json").read_text())["develop"]
    except (OSError, ValueError, KeyError):
        last = json.loads((d.parent / "last.json").read_text())
        if last.get("slot") != slot:   # an earlier night's commit: its result stands
            say("nightly %s left no summary: no status" % slot)
            return 1
        sha = last["sha"]
    state, desc, names = window_result(d, json.loads(fp.read_text())["names"] if fp.exists() else None)
    if by and state == "pending":
        if not APPROVAL.match(by):
            say("--by must be the GitHub comment that says why the checks went")
            return 2
        state, desc = "success", "accepted: " + by
    if state == "success":
        fp.write_text(json.dumps({"slot": slot, "by": by, "names": names}, indent=1))
    (state_dir() / "window-latest.md").write_text("# Full real window, nightly %s: %s\n\n%s\n" % (slot, state, desc))
    post_status(sha, state, desc, "nightly-window")
    return 0 if state == "success" else 1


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
    r.add_argument("--idle", action="store_true", help="not when a full check, a build or a timed job runs or waits")
    r.add_argument("--no-post", action="store_true")
    c = sub.add_parser("accept")
    c.add_argument("number", type=int)
    c.add_argument("--by", required=True)
    j = sub.add_parser("judge", help="a finished run, red only for WPT, again with the accepted list of develop")
    j.add_argument("number", type=int)
    j.add_argument("--no-post", action="store_true")
    sub.add_parser("window").add_argument("slot")
    w = sub.add_parser("accept-window")
    w.add_argument("slot")
    w.add_argument("--by", required=True)
    sub.add_parser("report").add_argument("run_dir")
    sub.add_parser("soon", help="exit 0 when a fixed run is due within so many minutes").add_argument("minutes", type=int)
    a = ap.parse_args(argv)
    if a.cmd == "poll":
        return poll(a.slot)
    if a.cmd == "soon":
        return 0 if soon(a.minutes) else 1
    if a.cmd == "accept":
        return accept(a.number, a.by)
    if a.cmd == "judge":
        return judge(a.number, not a.no_post)
    if a.cmd in ("window", "accept-window"):
        return window(a.slot, getattr(a, "by", None))
    if a.cmd == "report":
        rd = Path(a.run_dir)
        d = json.loads((rd / "tip.json").read_text())
        print(report(rd, checkout(), d, d["solo"]))
        return 0
    return run(a.day, not a.no_post, a.idle)


if __name__ == "__main__":
    sys.exit(main())
