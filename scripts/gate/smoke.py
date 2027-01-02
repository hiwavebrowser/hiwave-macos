#!/usr/bin/env python3
"""The pre-merge smoke: the per-PR check on Aftermath, posted as the commit status `aftermath-smoke`.

paths.py decides what runs: `lane` (a lane job) builds and runs the suites, then queues `window` as a serial job for
startup and the real-window SMOKE set. Rules and deadlines: docs/GATES.md (Pre-merge smoke).
"""
from __future__ import annotations

import argparse
import json
import os
import re
import shlex
import shutil
import signal
import subprocess
import sys
import threading
import time
import uuid
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import limits  # noqa: E402
import parse  # noqa: E402
import paths  # noqa: E402

REPO_SLUG = os.environ.get("SMOKE_REPO", "hiwavebrowser/hiwave-macos")
CONTEXT = "aftermath-smoke"
STARTUP_CHECK = "a2_chrome_boots"
HID_IDLE_S = 180
LANE_DEADLINE_S = int(os.environ.get("SMOKE_LANE_DEADLINE_S", "5400"))     # the whole lane phase
WINDOW_WAIT_S = int(os.environ.get("SMOKE_WINDOW_WAIT_S", "5400"))         # every wait in the window phase, together
SHARED_LOAD_MAX = float(os.environ.get("SMOKE_SHARED_LOAD_MAX", 40))   # an app check beside other jobs (18 cores)
DRIVER_S = int(os.environ.get("SMOKE_DRIVER_S", "1800"))
# The dev profile shares its build with the suites' (deps are opt-level 2); SMOKE_APP_PROFILE=parity for opt 3.
APP_PROFILE = os.environ.get("SMOKE_APP_PROFILE", "dev")
APP_BUILD = "build --profile %s -p hiwave-app --features rustkit,test-hooks" % APP_PROFILE
PASSED = re.compile(r"^test result: \w+\. (\d+) passed; (\d+) failed", re.M)
RESULT = re.compile(r"^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored", re.M)
LOCAL_SHARE = float(os.environ.get("SMOKE_LOCAL_SHARE", "0.15"))   # the smoke's own shard starts after the small suites
SHARD_START_S = int(os.environ.get("SMOKE_SHARD_START_S", "120"))   # a shard no lane took by then runs here


class Deadline(Exception):
    pass


def say(msg: str) -> None:
    print("[%s] %s" % (time.strftime("%H:%M:%S"), msg), flush=True)


def git(wt: Path, *args, check=True) -> str:
    return subprocess.run(["git", "-C", str(wt), *args], capture_output=True, text=True, check=check).stdout.strip()


GROUP: dict = {}   # group.py: the group this run checks. Its test commit is on no PR: a status on it goes to the members' heads


def post(sha: str, state: str, desc: str, enabled: bool) -> None:
    """The `aftermath-smoke` commit status on the PR head (description cut to GitHub's 140 characters)."""
    if GROUP and sha == GROUP["commit"]:
        import group
        say("GROUP %s %s: %s" % (GROUP["name"], state, desc))
        return group.post(GROUP, state, desc, enabled)
    say("STATUS %s %s: %s" % (CONTEXT, state, desc))
    if not enabled:
        return
    r = subprocess.run(["gh", "api", "-X", "POST", "repos/%s/statuses/%s" % (REPO_SLUG, sha),
                        "-f", "state=%s" % state, "-f", "context=%s" % CONTEXT, "-f", "description=%s" % desc[:140]],
                       capture_output=True, text=True)
    if r.returncode:
        say("status post failed: %s" % (r.stderr.strip()[:200]))


def wallclock(timeout_s: int, argv: list) -> list:
    w = Path.home() / ".claude/bin/wallclock"
    return [str(w), str(timeout_s), *argv] if w.exists() else argv


def run(cmd: list, log: Path, cwd: Path, env: dict, timeout_s: int) -> tuple[int, float]:
    """(rc, seconds); Deadline after timeout_s, with the command's own process group stopped."""
    t0 = time.time()
    with open(log, "w") as f:
        argv = wallclock(timeout_s, cmd)
        p = subprocess.Popen(argv, cwd=str(cwd), env=env, stdout=f, stderr=subprocess.STDOUT, start_new_session=True)
        try:   # wallclock stops it first when present; this is the backstop
            rc = p.wait(timeout=timeout_s + (60 if argv is not cmd else 0))
        except BaseException as e:   # a timeout, or the job itself being stopped
            try:
                os.killpg(p.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            p.wait()
            if isinstance(e, subprocess.TimeoutExpired):
                raise Deadline("%s passed its %ds limit" % (" ".join(cmd[:4]), timeout_s)) from None
            raise
    cut = parse.cut_short(log.read_text(errors="replace")) if rc == 0 else []
    if cut:   # cargo calls a test program that ended with exit code 0 in the middle of its suite a success
        say("RED %s: %s" % (log.stem, "; ".join(cut)))
        with open(log, "a") as f:
            f.write("error: test failed: %s\n" % "; ".join(cut))
    return rc or 101 * bool(cut), time.time() - t0


def mins(s: float) -> str:
    return "%dm%02ds" % (s // 60, s % 60)


def save(out: Path, st: dict) -> None:
    if GROUP and "group" in st:   # for the green file: which crates' suites ran here
        st["group"]["ran"] = GROUP["ran"] = {r["step"][len("test-"):]: r["tests"] for r in st["results"] if r["step"].startswith("test-") and r["tests"]}
    (out / "smoke.json").write_text(json.dumps(st, indent=1))


# ------------------------------------------------------------------ lane phase

def tests_run(log: Path) -> int:
    """passed + failed over every `test result:` line in a cargo test log; a target with no harness (`harness =
    false`: its own main, no result line) counts as one when cargo carried on past it."""
    blocks = re.split(r"^\s+Running ", log.read_text(errors="replace"), flags=re.M)
    n = sum(int(p) + int(f) for p, f in PASSED.findall(blocks[0]))
    for b in blocks[1:]:
        found = PASSED.findall(b)
        n += sum(int(p) + int(f) for p, f in found) if found else 1
    return n


FAILED_LIST = re.compile(r"^failures:\n((?:    \S+\n)+)\n*test result: FAILED\. \d+ passed; (\d+) failed", re.M)
OWN_RESULT = re.compile(r"^test result: FAILED\. \d+ passed; (\d+) failed(?:; \d+ ignored)?$", re.M)   # media_host (no libtest) prints no list; older branches: no "ignored"
FAILED_TARGETS = re.compile(r"^error: (\d+) targets? failed:$", re.M)   # cargo's last word with --no-fail-fast


def failed_tests(text: str, cargo: bool) -> list[str]:
    """The tests that failed, when they explain the whole failure; [] when anything else may have gone wrong (no build, a
    crash, a target without a result, output that is cut). cargo: a `cargo test --no-fail-fast` log, else one test binary's."""
    lists = [(names.split(), int(n)) for names, n in FAILED_LIST.findall(text)]
    lists += [(re.findall(r"^test (\S+) \.\.\. FAILED$", part, re.M), int(n)) for part in re.split(r"^ +Running ", text, flags=re.M) if not FAILED_LIST.search(part)
              for n in OWN_RESULT.findall(part)]
    results, red = len(RESULT.findall(text)), len(re.findall(r"^test result: FAILED", text, re.M))
    ended = FAILED_TARGETS.findall(text) == [str(red)] if cargo else results == 1
    if not lists or len(lists) != red or not ended or parse.cut_short(text) or any(len(names) != n for names, n in lists):
        return []
    return sorted({t for names, _ in lists for t in names})


HELD_UP = re.compile(r"^thread '(\S+)'(?: \(\d+\))? panicked at \S*test_gpu\.rs:\d+:\d+:\nGPU test guard: waited \d+s for `(\S+)` to finish with the "
                     r"GPU; that test is hung or kept a GPU engine alive while waiting on a helper thread$", re.M)
HELD_UP_MAX = 40   # more than this is a hung GPU, not one slow test
# The guard since #2369 makes no test wait-and-fail: HELD_UP is the line of heads before it. A holder past its limit ends
# the test program with exit 101 and this line, before the program's result.
GPU_HUNG = re.compile(r"^GPU test guard: `(\S+)` has held the GPU for \d+\.\d s, past its limit of \d+\.\d s: it is hung, or keeps a "
                      r"GPU engine alive while waiting on a helper thread\. Ending the test run\.$", re.M)


def hung_on_gpu(text: str) -> list[str]:
    """The tests the engine's GPU guard ended the run for. Their program has no result, so failed_tests is [] and nothing
    runs again or is settled (here, in flaky.rerun, or on the tip); this names them, and a hang is red even if read alone."""
    return sorted(set(GPU_HUNG.findall(text)))


def held_up(text: str) -> dict[str, str]:
    """{test: the test it waited for}: failed tests whose one panic is the engine's GPU guard (tests/test_gpu.rs) giving up
    on a test that failed too or was slow (libtest names it after 60 s) in this same log."""
    out = {}
    for test, part in re.findall(r"^---- (\S+) stdout ----\n(.*?)(?=^---- \S+ stdout ----$|^failures:$)", text, re.M | re.S):
        said = HELD_UP.findall(part)
        if len(said) == 1 and part.count("panicked at") == 1 and said[0][0] == test:
            by = said[0][1]
            if re.search(r"^test %s (\.\.\. FAILED|has been running for over \d+ seconds)$" % re.escape(by), text, re.M):
                out[test] = by
    return out


def may_be_settled(open_: dict, crate: str, tests: list, held: dict) -> bool:
    """Whether Repaired.settle may still forgive these: every one is listed, or gave up waiting for a listed one."""
    waited = [t for t in tests if (crate, t) not in open_ and (crate, held.get(t)) in open_]
    return bool(tests) and len(waited) <= HELD_UP_MAX and all((crate, t) in open_ or t in waited for t in tests)


class Repaired:
    """repaired_tests.txt for one PR head: the tests whose repair is on develop and not yet in this branch. When they alone
    failed in a suite, each runs again by itself, once unless its line allows more; all pass: the suite is green and the status names them. Tests that gave up waiting for a listed one count with it (held_up)."""

    def __init__(self, wt: Path, sha: str, out: Path):
        self.wt, self.out, self.settled, self.open = wt, out, [], {}
        for line in (HERE / "repaired_tests.txt").read_text().splitlines():
            if line.strip() and not line.startswith("#"):
                crate, test, commit, pr, *runs = line.split()
                if self.has("origin/develop", commit) and not self.has(sha, commit):
                    self.open[(crate, test)] = (pr, int(runs[0]) if runs else 1)

    def has(self, ref: str, commit: str) -> bool:
        return subprocess.run(["git", "-C", str(self.wt), "merge-base", "--is-ancestor", commit, ref], capture_output=True).returncode == 0

    def settle(self, crate: str, tests: list, alone, held: dict | None = None) -> str | None:
        """None when every one of `tests` is listed, or held up by a listed one, and passes by itself; else what to add to the failure.
        alone(test, log) runs that one test and returns the exit code."""
        held = {t: by for t, by in (held or {}).items() if t in tests and (crate, t) not in self.open and (crate, by) in self.open}
        if not tests or any((crate, t) not in self.open and t not in held for t in tests):
            return ""
        if len(held) > HELD_UP_MAX:
            return " (%d tests held up, more than %d)" % (len(held), HELD_UP_MAX)
        done = []
        for t in sorted(tests, key=lambda t: t in held):   # the listed ones first
            pr, most = self.open[(crate, t)] if t not in held else (self.open[(crate, held[t])][0], 1)
            for i in range(1, most + 1):
                log = self.out / "logs" / ("alone-%s-%d.log" % (crate, len(list((self.out / "logs").glob("alone-*.log")))))
                rc = alone(t, log)
                ran = PASSED.findall(log.read_text(errors="replace"))
                ok = rc == 0 and sum(int(p) for p, _ in ran) >= 1 and not any(int(f) for _, f in ran)
                say("%s %s; repaired on develop by %s; by itself, run %d of at most %d: %s" % (
                    t, "was held up by " + held[t] if t in held else "failed", pr, i, most, "passed" if ok else "FAILED (rc %d)" % rc))
                if ok:
                    break
            else:
                return " (%s failed by itself too%s)" % (t.rsplit("::", 1)[-1][:50], ", %d times" % most if most > 1 else "")
            done.append({"crate": crate, "test": t, "pr": pr, "runs": i, "most": most, **({"held_up_by": held[t]} if t in held else {})})
        self.settled += done
        return None


def settled_note(settled: list) -> str:
    """For the status, short enough for its 140 characters: the tests a run by itself settled. Full names: log and smoke.json."""
    waits = [s["held_up_by"].rsplit("::", 1)[-1] for s in settled if "held_up_by" in s]
    settled = [s for s in settled if "held_up_by" not in s]
    cut = 44 // max(1, len(settled) + len(set(waits)))   # three or more: the PRs only
    short = [(n if len(n) <= cut else n[:cut - 2] + ".." if cut > 20 else "", s["pr"] + (", run %d of %d" % (s["runs"], s["most"]) if s["most"] > 1 else "")) for s in settled for n in [s["test"].rsplit("::", 1)[-1]]]
    said = [("%s (%s)" % s).strip() for s in short]
    said += ["%d held up by %s" % (waits.count(w), w if len(w) <= max(cut, 20) else w[:max(cut, 20) - 2] + "..") for w in sorted(set(waits))]
    return "; passed alone: " + ", ".join(said) if said else ""


def metadata(wt: Path, env: dict) -> dict:
    r = subprocess.run(["cargo", "metadata", "--format-version", "1", "--no-deps"], cwd=str(wt), env=env,
                       capture_output=True, text=True, timeout=300)
    if r.returncode:
        raise RuntimeError("cargo metadata rc %d: %s" % (r.returncode, r.stderr.strip()[:200]))
    return json.loads(r.stdout)


def pr_head(a, wt: Path) -> tuple[str, str] | None:
    """(the PR's head, where it left develop), or None when the head is not the asked one."""
    git(wt, "fetch", "-q", "origin", "pull/%d/head" % a.pr)   # alone, so FETCH_HEAD is the PR head
    sha = git(wt, "rev-parse", "FETCH_HEAD")
    if a.sha and a.sha != sha:
        say("pull/%d/head is %s, not the asked %s: stopping" % (a.pr, sha[:8], a.sha[:8]))
        if len(a.sha) == 40:   # a push landed after the poller queued this head: its `pending` must not stay
            post(a.sha, "error", "superseded by %s before the smoke started; not run" % sha[:8], a.post)
        return None
    return sha, git(wt, "merge-base", "origin/develop", sha)


def build_env(a, wt: Path, target: str | None = None) -> dict:
    env = {**os.environ, "CARGO_TARGET_DIR": str(target or a.target or wt / "target"), "CARGO_INCREMENTAL": "0"}
    if os.environ.get("SMOKE_CARGO_JOBS"):
        env["CARGO_BUILD_JOBS"] = os.environ["SMOKE_CARGO_JOBS"]
    return env


class Reds:
    """Says a red when it happens: the check goes on for half an hour after it, and nobody looked (g9, 2026-12-24). One `RED`
    line in the job's log and in gate-state/red.log (one file for all checks, to wake on), the group's file, the statuses."""

    def __init__(self, a, out: Path, sha: str):
        self.a, self.out, self.sha, self.said = a, out, sha, []
        self.lock, self.over = threading.Lock(), threading.Event()

    def say(self, step: str, tests: list) -> None:
        with self.lock:
            if step in self.said or self.over.is_set():
                return
            self.said.append(step)
            what = "%s: %s" % (step, ", ".join(tests[:5]) + (" and %d more" % (len(tests) - 5) if len(tests) > 5 else "") if tests else "see its log")
            say("RED %s" % what)
            try:   # saying it is extra: a file that cannot be written must not end the check, nor this thread
                with open(qdir_of().parent / "red.log", "a") as f:   # GATE_STATE_DIR/red.log
                    f.write("%s RED %s %s\n" % (time.strftime("%F %T"), self.out.name, what))
                if GROUP:
                    import group
                    group.note_red(GROUP["name"], what)
            except (OSError, ValueError) as e:
                say("this red is not noted everywhere: %s: %s" % (type(e).__name__, e))
            post(self.sha, "pending", "RED so far: %s; the rest still runs" % ", ".join(self.said), self.a.post)

    def watch(self, h: dict, open_: dict) -> None:
        """The lane shards end long before this job reads their logs (finish_sharded)."""
        left = [n for n, _ in h.get("jobs", [])[1:]]
        while left and not self.over.wait(20):
            for n in list(left):
                log = qdir_of() / "done" / (n + ".log")
                text = log.read_text(errors="replace") if log.exists() else ""
                m = re.search(r"^EXIT (\S+)", text, re.M)
                if not m:
                    continue
                left.remove(n)
                tests = failed_tests(text, cargo=False)
                if m[1] != "0" and (hung_on_gpu(text) or not may_be_settled(open_, h["crate"], tests, held_up(text))):   # a repaired test runs again by itself first
                    self.say(n, tests or ["%s held the GPU past its limit" % t for t in hung_on_gpu(text)])

    def end(self) -> None:
        with self.lock:   # whoever posts the result does so after the last "pending"
            self.over.set()


def lane(a) -> int:
    t0 = time.time()
    wt, out = Path(a.wt), Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    (out / "logs").mkdir(exist_ok=True)
    GROUP.clear()
    if getattr(a, "group", None):
        import group
        group.open_(a, wt)   # before anything can fail: from here on a failure gives every member its own check back
    git(wt, "fetch", "-q", "origin", "+develop:refs/remotes/origin/develop")
    head = group.start(a, wt) if getattr(a, "group", None) else pr_head(a, wt)
    if not head:
        return 2
    sha, base = head
    a.posted_sha = sha
    git(wt, "checkout", "-q", "--detach", sha)
    st = {"pr": a.pr, "sha": sha, "base": base, "start": t0, "run_id": uuid.uuid4().hex, "results": []}
    env = build_env(a, wt)
    if GROUP:
        st["group"], st["target"] = dict(GROUP), env["CARGO_TARGET_DIR"]
    post(sha, "pending", "running: build and suites", a.post)
    md = metadata(wt, env)
    pl = paths.plan(paths.changed(wt, base, sha), wt, metadata=md, revs=paths.span(wt, base, sha))
    if GROUP.get("window"):   # asked for by whoever cut the group: the whole window set, whatever the paths say
        pl["smoke"] = [s for s in paths.SMOKE if s in pl["smoke"] or s in ("startup", "realwindow")]
    if GROUP.get("after"):   # a repair after a red: the suites it cannot change are taken over
        pl = group.rest(pl, wt, md)
        st["group"] = dict(GROUP)
    st["plan"] = {k: pl[k] for k in ("stages", "smoke", "tip_gate", "workspace", "touched", "edited", "suites")}
    save(out, st)
    say("plan: smoke %s; tip gate %s; suites %s" % (pl["smoke"], pl["tip_gate"], [s["crate"] for s in pl["suites"]]))
    if bare := paths.testless(wt, sha, paths.changed(wt, base, sha)):   # known now, not after half an hour (ran_nothing)
        say("WARNING: this changes %s, which has no test: 0 tests ran is red" % ", ".join(bare))
        post(sha, "pending", "running: build and suites; will end red: no test in %s" % ", ".join(bare), a.post)
    if not pl["smoke"]:
        post(sha, "success", "CI only (docs/scripts paths); tip gate: %s" % (", ".join(pl["tip_gate"]) or "none"), a.post)
        return 0
    wait_for(lambda: disk_low(wt), "disk", t0 + LANE_DEADLINE_S, 60)   # the runner checked it too, a moment ago
    window_tests = [s for s in pl["suites"] if s["window_args"]]
    window = [c for c in ("startup", "realwindow") if c in pl["smoke"]]
    steps = [("app", shlex.split(APP_BUILD), None)] if window else []
    # --no-fail-fast: a suite goes on past a failed target, so a repaired test does not hide the targets after it
    steps += [("test-%s" % s["crate"], shlex.split(s["args"]) + ["--no-fail-fast"], s["crate"]) for s in pl["suites"] if s["args"] and s.get("shards", 1) < 2]
    steps += [("build-window-%s" % s["crate"], shlex.split(s["window_args"]) + ["--no-run"], None) for s in window_tests]
    failed, total, repaired = [], 0, Repaired(wt, sha, out)
    st["settled"] = repaired.settled
    reds = a.reds = Reds(a, out, sha)
    sharded = [start_sharded(s, wt, out, env, t0, st["run_id"]) for s in pl["suites"] if s["args"] and s.get("shards", 1) >= 2]
    for h in sharded:
        threading.Thread(target=reds.watch, args=(h, repaired.open), daemon=True).start()
    for name, cmd, crate in steps:
        left = LANE_DEADLINE_S - (time.time() - t0)
        if left <= 0:
            raise Deadline("lane deadline %ds passed before %s" % (LANE_DEADLINE_S, name))
        log = out / "logs" / (name + ".log")
        rc, secs = run(["nice", "-n", "10", "cargo", *cmd], log, wt, env, int(left))
        n = tests_run(log) if crate else None
        st["results"].append({"step": name, "cmd": " ".join(cmd), "rc": rc, "wall_s": round(secs), "tests": n})
        save(out, st)
        say("%s rc %d in %s%s" % (name, rc, mins(secs), "" if n is None else ", %d tests" % n))
        if rc:
            why = repaired.settle(crate, failed_tests(log.read_text(errors="replace"), cargo=True), lambda t, to: run(
                ["nice", "-n", "10", "cargo", *cmd, "--", "--exact", t], to, wt, env, max(1, int(LANE_DEADLINE_S - (time.time() - t0))))[0]) if crate else ""
            if why is not None:
                failed.append(name + why)
                reds.say(name, failed_tests(log.read_text(errors="replace"), cargo=True) if crate else [])
        elif crate and ran_nothing(crate, n, pl):
            failed.append("%s (0 tests ran)" % name)
        total += n or 0
    for h in sharded:   # heavy suites: their lane shards ran while the steps above did (docs/GATES.md)
        ts = time.time()
        n, bad = finish_sharded(h, wt, out, env, t0, repaired)
        st["results"].append({"step": "test-%s" % h["crate"], "sharded": True, "tests": n, "failed": bad,
                              "wall_s": round(time.time() - ts)})
        save(out, st)
        failed += bad
        for b in bad:
            log = out / "logs" / (b.split()[0] + ".log")
            reds.say(b.split()[0], failed_tests(log.read_text(errors="replace"), cargo=False) if log.exists() else [])
        if ran_nothing(h["crate"], n, pl):
            failed.append("test-%s (0 tests ran)" % h["crate"])
        total += n
    reds.end()
    if not failed and pl["suites"] and total == 0 and not window_tests:
        failed.append("suites (0 tests ran)")
    if failed:
        st["failed"] = failed
        save(out, st)
        if GROUP and group.queue_find(a, out, st):
            return 1
        post(sha, "failure", "FAIL %s (%s)" % (", ".join(failed), mins(time.time() - t0)), a.post)
        return 1
    if not window and not window_tests:
        post(sha, "success", "%d tests green in %s%s; tip gate: %s" % (
            total, mins(time.time() - t0), settled_note(repaired.settled), ", ".join(pl["tip_gate"]) or "none"), a.post)
        return 0
    if window:
        bins = out / "bins"
        bins.mkdir(exist_ok=True)
        shutil.copy2(Path(env["CARGO_TARGET_DIR"]) / ("debug" if APP_PROFILE == "dev" else APP_PROFILE) / "hiwave", bins / "hiwave-th")
    st["window"] = ([STARTUP_CHECK] + (rw_smoke_checks() if "realwindow" in window else [])) if window else []
    st["window_tests"] = [s["window_args"] for s in window_tests]
    st["target"] = env["CARGO_TARGET_DIR"]
    st["lane_s"], st["lane_tests"] = round(time.time() - t0), total
    save(out, st)
    if not getattr(a, "lane_only", False):
        trim(a, out, st, env)
    post(sha, "pending", "%d tests green in %s%s; real window queued" % (total, mins(st["lane_s"]), settled_note(repaired.settled)), a.post)
    return 0 if getattr(a, "lane_only", False) else queue_window(a, out)


def disk_low(path: Path) -> str:
    free, floor = shutil.disk_usage(path).free // (1 << 30), limits.get("DISK_BUILD_MIN_GB")
    return "disk %d GB free < %d" % (free, floor) if free < floor else ""


def ran_nothing(crate: str, n: int, pl: dict) -> bool:
    """A crate the diff edits whose suite ran no test proves nothing. Crates swept in by a whole-workspace run or
    as reverse dependencies may have no tests."""
    return n == 0 and crate in pl["edited"]


def partition(names: list[str], k: int, local_share: float = 0.0) -> list[list[str]]:
    """k shards of full test names (run with --exact: a substring filter like `console` matched most of the suite),
    grouped by top-level module. Shard 0 (the smoke's own, which starts after the small suites) gets local_share of
    the tests, the lane shards an even split of the rest; groups go largest first to the shard furthest under."""
    groups = {}
    for n in names:
        groups.setdefault(n.split("::", 1)[0], []).append(n)
    target = [len(names) * local_share] + [len(names) * (1 - local_share) / (k - 1)] * (k - 1) if k > 1 else [len(names)]
    shards = [[] for _ in range(k)]
    for _, members in sorted(groups.items(), key=lambda g: (-len(g[1]), g[0])):
        i = max(range(k), key=lambda j: (target[j] - len(shards[j]), -j))
        shards[i].extend(members)
    return [shards[0]] + [sh for sh in shards[1:] if sh]   # an empty lane shard would run every test (--exact, no names)


def counted(log: Path) -> int:
    """passed + failed + ignored over a log's `test result:` lines."""
    return sum(int(a) + int(b) + int(c) for a, b, c in RESULT.findall(log.read_text(errors="replace")))


def cargo_env(wt: Path) -> str:
    """export lines for .cargo/config.toml [env] (RUST_MIN_STACK): cargo sets it only for what it runs itself."""
    import tomllib
    try:
        table = tomllib.loads((wt / ".cargo/config.toml").read_text()).get("env", {})
    except (OSError, tomllib.TOMLDecodeError):
        return ""
    vals = {k: (v.get("value") if isinstance(v, dict) else v) for k, v in table.items()}
    return "".join("export %s=%s\n" % (k, shlex.quote(str(v))) for k, v in vals.items() if v is not None)


def built_tests(stdout: str) -> list[tuple[str, str, str, Path]]:
    """[(name, kind, binary, package folder)] of the test binaries in a `cargo test --no-run --message-format=json` output."""
    out = []
    for line in stdout.splitlines():
        try:
            m = json.loads(line)
        except ValueError:
            continue
        if m.get("reason") == "compiler-artifact" and m.get("executable") and (m.get("profile") or {}).get("test"):
            out.append((m["target"]["name"], "lib" if "lib" in m["target"]["kind"] else "test", m["executable"], Path(m["manifest_path"]).parent))
    return out


def keep_window_tests(suites: list[str], wt: Path, out: Path, env: dict) -> list[str]:
    """What the window phase needs of a build for its window tests: the binaries, put into <out>/bins, and one script per
    suite that runs them by path and writes cargo's own lines (the readers of the log know those). -> the scripts.
    RuntimeError when one of the tests has no binary: the build stays then, and the window phase uses cargo."""
    scripts, bins = [], out / "bins"
    bins.mkdir(exist_ok=True)
    for i, args in enumerate(suites):
        r = subprocess.run(["cargo", *shlex.split(args), "--no-run", "--message-format=json-render-diagnostics"], cwd=str(wt), env=env,
                           capture_output=True, text=True, timeout=900)
        want, crate = re.findall(r"--test (\S+)", args), re.search(r"-p (\S+)", args).group(1)
        got = {n: (exe, pkg) for n, kind, exe, pkg in built_tests(r.stdout) if kind == "test"}
        if r.returncode or not want or sorted(got) != sorted(want):
            raise RuntimeError("%s: rc %d, binaries of %s, asked for %s" % (crate, r.returncode, sorted(got), sorted(want)))
        q, body = shlex.quote, "#!/bin/bash\n# %s\nrc=0\n%s" % (args, cargo_env(wt))
        for n in want:
            exe, pkg = got[n]
            to = bins / Path(exe).name
            to.unlink(missing_ok=True)
            try:
                os.link(exe, to)
            except OSError:
                shutil.copy2(exe, to)
            body += ("export CARGO_MANIFEST_DIR=%s CARGO_PKG_NAME=%s; cd %s || exit 4\n"
                     "if [ -x %s ]; then echo %s; %s || { rc=101; echo %s; }; else rc=4; echo %s; fi\n") % (
                q(str(pkg)), q(crate), q(str(pkg)), q(str(to)), q("     Running tests/%s.rs (%s)" % (n, to)), q(str(to)),
                q("error: test failed, to rerun pass `-p %s --test %s`" % (crate, n)), q("error: %s is gone, not run: %s" % (n, to)))
        f = bins / ("window-tests-%d.sh" % i)
        f.write_text(body + "exit $rc\n")
        scripts.append(str(f))
    return scripts


def drop_build(target: Path) -> None:
    """The lane part's build, 3 to 12 GB: with a system dialog open a dozen of them waited for their window phase at once."""
    free, t0 = shutil.disk_usage(target.parent).free, time.time()
    gone = target.with_name(target.name + ".gone")
    try:
        shutil.rmtree(gone, ignore_errors=True)   # a stopped run may have left one
        target.rename(gone)
        shutil.rmtree(gone, ignore_errors=True)
    except OSError as e:   # the space only; what the window phase needs is in place
        say("the build could not be removed: %s: %s" % (type(e).__name__, e))
        return
    say("the build is gone, the window phase has what it needs: %.1f GB freed in %.0f s" % (
        (shutil.disk_usage(target.parent).free - free) / 2**30, time.time() - t0))


def trim(a, out: Path, st: dict, env: dict, busy=None) -> bool:
    """Keep the window phase's binaries and let the build go; only a build this job owns (--remove-after). busy(target): who
    still uses it, asked when `window_bins` is saved already: a window phase that starts after that reads it."""
    target = Path(st["target"])
    if str(target) not in (getattr(a, "remove_after", None) or []) or not target.is_dir():
        return False
    try:
        st["window_bins"] = keep_window_tests(st["window_tests"], Path(a.wt), out, env)
    except (RuntimeError, OSError, subprocess.TimeoutExpired) as e:
        say("the build stays for the window phase: %s: %s" % (type(e).__name__, str(e)[:300]))
        return False
    save(out, st)
    if busy and (who := busy(target)):
        say("the build stays: %s" % who)
        return False
    drop_build(target)
    return True


def trim_waiting(a) -> int:
    """`smoke.py trim`. A window phase that runs, or only waits for the screen, keeps the smoke.json it began with and writes
    it back when it gives up: its build stays (in_use finds it by its arguments)."""
    import cleanup
    out = Path(a.out)
    st = json.loads((out / "smoke.json").read_text())
    if "lane_s" not in st or st.get("failed") or not Path(st["target"]).is_dir():
        say("nothing to trim: its lane part is not done and green, or its build is gone")
        return 1
    jobs = [f for pat in ("-w*.cmd", "-w*.cmd.held") for f in qdir_of().glob(out.name + pat)]
    tools = [m.group(1) for f in jobs for m in [re.search(r"(\S+/smoke\.py) window ", f.read_text())] if m]
    if not tools or any("window_bins" not in Path(t).read_text() for t in tools):   # an older one would build it all again, with the window held
        say("not trimmed: %s" % ("the tool copy of its window phase does not know window_bins" if tools else "no window phase of it waits"))
        return 1
    if st["window"] and not os.access(out / "bins/hiwave-th", os.X_OK):
        say("not trimmed: bins/hiwave-th is not there")
        return 1
    return 0 if trim(a, out, st, build_env(a, Path(a.wt), st["target"]), cleanup.in_use) else 1


SHARDS: dict[str, str] = {}   # lane shard job name -> its test binary, for stop_shards


def start_sharded(s: dict, wt: Path, out: Path, env: dict, t0: float, run_id: str = "") -> dict:
    """Build the crate's tests once and queue lib-test shards 1..N-1 as lane jobs on that binary (read-only)."""
    crate, k = s["crate"], s["shards"]
    log = out / "logs" / ("build-%s.log" % crate)
    cmd = shlex.split(s["args"]) + ["--no-run", "--message-format=json-render-diagnostics"]
    with open(log, "w") as f:
        r = subprocess.run(["nice", "-n", "10", "cargo", *cmd], cwd=str(wt), env=env, stdout=subprocess.PIPE, stderr=f,
                           text=True, timeout=max(60, LANE_DEADLINE_S - (time.time() - t0)))
    if r.returncode:
        return {"crate": crate, "bad": ["build-%s rc %d" % (crate, r.returncode)]}
    lib_bin, others, pkg_dir = None, [], None
    for _, kind, exe, pkg_dir in built_tests(r.stdout):   # `cargo test -p <crate>` builds test executables for that crate only
        if kind == "lib":
            lib_bin = exe
        else:
            others.append(exe)
    if not lib_bin:
        return {"crate": crate, "bad": ["build-%s: no lib test binary" % crate]}
    names = [l[:-len(": test")] for l in subprocess.run([lib_bin, "--list", "--format", "terse"], cwd=str(pkg_dir),
             capture_output=True, text=True, timeout=120).stdout.splitlines() if l.endswith(": test")]
    parts = partition(names, k, LOCAL_SHARE)
    q = qdir_of() / "lanes"
    renv = cargo_env(wt) + "export CARGO_MANIFEST_DIR=%s CARGO_PKG_NAME=%s\n" % (shlex.quote(str(pkg_dir)), shlex.quote(crate))
    jobs, sha = [], git(wt, "rev-parse", "HEAD")

    def script(name: str, what: str, filt: list) -> str:
        return "#!/bin/bash\n# %s: %s of %s's lib tests for the pre-merge smoke (smoke.py)\n%scd %s || exit 4\n%sexec %s --exact %s\n" % (
            name, what, crate, shard_preflight(name, wt, sha, lib_bin), shlex.quote(str(pkg_dir)), renv,
            shlex.quote(lib_bin), " ".join(shlex.quote(f) for f in filt))
    for i, filt in enumerate(parts):
        name = shard_name(out, run_id, crate, i)
        body = script(name, "shard %d/%d" % (i + 1, len(parts)), filt)
        (out / (name + ".sh")).write_text(body)
        if i:
            tmp = q / (name + ".cmd.tmp")
            tmp.write_text(body)
            tmp.rename(q / (name + ".cmd"))
            SHARDS[name] = lib_bin
        jobs.append((name, filt))
    say("%s: %d lib tests in %d shards (%s); %d other test targets here" % (
        crate, len(names), len(parts), ", ".join(str(len(f)) for _, f in jobs), len(others)))
    return {"crate": crate, "bad": [], "jobs": jobs, "others": others, "pkg_dir": pkg_dir, "queued_at": time.time(),
            "script": script}


def shard_name(out: Path, run_id: str, crate: str, i: int) -> str:
    """The run id keeps two smokes of one head (a rerun) from stopping each other's shards."""
    return "%s-%s-%s-s%d" % (out.name, run_id[:8], crate, i)


def shard_preflight(name: str, wt: Path, sha: str, exe: str) -> str:
    """A shard reads fixtures from the checkout at run time: a checkout gone or moved to another commit
    (a later job re-cloned it) fails the shard at once instead of failing its tests one by one."""
    q = shlex.quote
    return ("[ \"$(git -C %s rev-parse HEAD 2>/dev/null)\" = %s ] || { echo %s; exit 4; }\n"
            "[ -x %s ] || { echo %s; exit 4; }\n") % (
        q(str(wt.resolve())), sha, q("smoke shard %s: checkout %s is missing or no longer at %s; not run" % (name, wt, sha[:8])),
        q(exe), q("smoke shard %s: test binary %s is missing; not run" % (name, exe)))


def stop_shards() -> list[str]:
    """A stopped smoke takes its lane shards with it: queued ones leave the queue, and running ones get SIGTERM
    by the pid in running/<name>.pid, only when that pid is still this shard (bash on its .cmd or its binary)."""
    lanes, said = qdir_of() / "lanes", []
    for name, exe in list(SHARDS.items()):
        try:
            (lanes / (name + ".cmd")).unlink()
            said.append("%s unqueued" % name)
            continue
        except FileNotFoundError:
            pass
        pf = lanes / "running" / (name + ".pid")
        for _ in range(5):   # the runner moves the .cmd before it writes the pid file
            if pf.exists() or not (lanes / "running" / (name + ".cmd")).exists():
                break
            time.sleep(1)
        try:
            pid = int(pf.read_text().split()[1])
            cmd = subprocess.run(["ps", "-o", "command=", "-p", str(pid)], capture_output=True, text=True).stdout
        except (OSError, IndexError, ValueError):
            continue
        if "/running/%s.cmd" % name in cmd or cmd.startswith(exe):   # lane_job.sh passes the signal on
            try:
                os.kill(pid, signal.SIGTERM)
                said.append("%s pid %d stopped" % (name, pid))
            except ProcessLookupError:
                pass
    SHARDS.clear()
    return said


def finish_sharded(h: dict, wt: Path, out: Path, env: dict, t0: float, repaired: Repaired | None = None) -> tuple[int, list[str]]:
    """Run shard 0 and the other test targets here, take back shards no lane started, collect the rest."""
    if h["bad"]:
        return 0, h["bad"]
    crate, jobs, others, pkg_dir, ts = h["crate"], h["jobs"], h["others"], h["pkg_dir"], h["queued_at"]
    q = qdir_of() / "lanes"
    bad, n, times = [], 0, {}
    local = [jobs[0][0]]
    if jobs[0][1]:   # an empty shard 0 must not run: --exact with no names runs every test
        times[jobs[0][0]] = run(["bash", str(out / (jobs[0][0] + ".sh"))], out / "logs" / (jobs[0][0] + ".log"), wt, env,
                                int(LANE_DEADLINE_S - (time.time() - t0)))
    else:
        (out / "logs" / (jobs[0][0] + ".log")).write_text("")
        times[jobs[0][0]] = (0, 0.0)
    for exe in others:   # integration tests: whole, here
        nm = "%s-%s" % (crate, Path(exe).name.rsplit("-", 1)[0])
        rc2, secs2 = run([exe], out / "logs" / (nm + ".log"), pkg_dir, {**env, "CARGO_MANIFEST_DIR": str(pkg_dir)},
                         int(LANE_DEADLINE_S - (time.time() - t0)))
        n += tests_run(out / "logs" / (nm + ".log"))
        if rc2:
            bad.append("%s rc %d" % (nm, rc2))
    for name, _ in jobs[1:]:   # a shard no lane started within SMOKE_SHARD_START_S: take it back and run it here
        cmd_f = q / (name + ".cmd")
        while cmd_f.exists() and time.time() - ts < SHARD_START_S:
            time.sleep(5)
        try:
            cmd_f.rename(out / (name + ".taken"))
        except OSError:
            continue
        local.append(name)
        times[name] = run(["bash", str(out / (name + ".sh"))], out / "logs" / (name + ".log"), wt, env,
                          int(LANE_DEADLINE_S - (time.time() - t0)))
    done = qdir_of() / "done"
    for name, _ in jobs[1:]:
        if name in local:
            continue
        lg = done / (name + ".log")
        while not re.search(r"^EXIT ", lg.read_text(errors="replace") if lg.exists() else "", re.M):
            if time.time() - t0 > LANE_DEADLINE_S:
                raise Deadline("shard %s did not finish by the lane deadline" % name)
            time.sleep(10)
        text = lg.read_text(errors="replace")
        shutil.copy2(lg, out / "logs" / (name + ".log"))
        m = re.search(r"^EXIT (\S+)", text, re.M)
        rc = int(m.group(1)) if m.group(1).isdigit() else 99
        st_ = re.search(r"^\[(\d{4}-\d\d-\d\d \d\d:\d\d:\d\d)\] START", text, re.M)
        en_ = re.search(r"^EXIT \S+ (\d{4}-\d\d-\d\d \d\d:\d\d:\d\d)", text, re.M)
        secs = (time.mktime(time.strptime(en_.group(1), "%Y-%m-%d %H:%M:%S")) -
                time.mktime(time.strptime(st_.group(1), "%Y-%m-%d %H:%M:%S"))) if st_ and en_ else -1
        times[name] = (rc, secs)
    for name, filt in jobs:
        rc, secs = times[name]
        got, want = counted(out / "logs" / (name + ".log")), len(filt)
        say("%s rc %d in %s, %d of %d tests%s" % (name, rc, mins(max(secs, 0)), got, want, " (here)" if name in local else " (lane)"))
        n += got
        if rc:
            def alone(t: str, to: Path) -> int:   # the same binary and environment as the shard
                f = to.with_suffix(".sh")
                f.write_text(h["script"](to.stem, "one", [t]))
                return run(["bash", str(f)], to, wt, env, max(1, int(LANE_DEADLINE_S - (time.time() - t0))))[0]
            text = (out / "logs" / (name + ".log")).read_text(errors="replace")
            hung = hung_on_gpu(text)
            why = (" (%s held the GPU past its limit; the run ended)" % ", ".join(t.rsplit("::", 1)[-1][:50] for t in hung) if hung else
                   repaired.settle(crate, failed_tests(text, cargo=False), alone, held_up(text)) if repaired and rc == 101 and got == want else "")
            if why is not None:
                bad.append("%s rc %d%s" % (name, rc, why))
        elif got != want:
            bad.append("%s ran %d of %d tests" % (name, got, want))
    return n, bad


def qdir_of() -> Path:
    return Path(os.environ.get("GATE_QUEUE_DIR") or Path(os.environ.get("GATE_STATE_DIR", Path.home() / "repos/gate-state")) / "queue")


def rw_smoke_checks() -> list[str]:
    return [l.split()[0] for l in (HERE / "rw_smoke.txt").read_text().splitlines() if l.strip() and not l.startswith("#")]


def queue_window(a, out: Path, again: int = 0, at: float | None = None) -> int:
    """The window phase as a serial-queue job: the real window never runs in a lane. Each further try has a name of its own
    (`-w2`, ...): the serial runner moves a job's file to done/ by name when the job ends, a new one under that name included. at: its place (mtime)."""
    q = Path(os.environ.get("GATE_QUEUE_DIR") or Path(os.environ.get("GATE_STATE_DIR", Path.home() / "repos/gate-state")) / "queue")
    name = "%s-w%s" % (out.name, again + 1 if again else "")
    body = "#!/bin/bash\n# %s: the pre-merge smoke's real-window phase for %s (scripts/gate/smoke.py)\n" % (name, a.pr if GROUP else "#%d" % a.pr)
    body += "export PATH=%s\n" % shlex.quote(os.environ.get("PATH", ""))
    body += "cd %s && %s %s window --out %s --wt %s%s%s\n" % (
        shlex.quote(str(a.wt)), shlex.quote(sys.executable), shlex.quote(str(HERE / "smoke.py")),
        shlex.quote(str(out)), shlex.quote(str(a.wt)), " --post" if a.post else "",
        "".join(" --remove-after %s" % shlex.quote(r) for r in (getattr(a, "remove_after", None) or [])))
    tmp = q / (name + ".cmd.tmp")
    tmp.write_text(body)
    if at:
        os.utime(tmp, (at, at))
    tmp.rename(q / (name + ".cmd"))
    a.window_queued = True   # the window job removes the --remove-after paths, not this phase
    say("queued the window phase as serial job %s" % name)
    return 0


# ------------------------------------------------------------------ window phase (serial queue)

def holder(share: Path, m: str) -> int | None:
    """The live pid gate.<m> names (gate_busy.sh's "<what> since <date> pid N"), or None."""
    try:
        last = (share / ("gate.%s" % m)).read_text().split()
    except OSError:
        return None
    if len(last) >= 2 and last[-2] == "pid" and last[-1].isdigit():
        try:
            os.kill(int(last[-1]), 0)
            return int(last[-1])
        except OSError:
            pass
    return None


def timed_holds(share: Path, me: int | None = None) -> bool:
    """A live holder other than `me` of gate.busy / gate.handed (a timed run) or gate.smoke (another smoke)."""
    return any(holder(share, m) not in (None, me) for m in ("busy", "handed", "smoke"))


def lanes_running(qdir: Path) -> list[str]:
    """Lane jobs still alive (lanes/running/<name>.pid: "<slot> <pid>")."""
    out = []
    for f in (qdir / "lanes" / "running").glob("*.pid"):
        try:
            os.kill(int(f.read_text().split()[-1]), 0)
            out.append(f.stem)
        except (OSError, ValueError, IndexError):
            pass
    return out


def mark(share: Path, m: str, what: str) -> None:
    f = share / ("gate.%s" % m)
    tmp = f.with_name(f.name + ".tmp.%d" % os.getpid())
    tmp.write_text("%s since %s pid %d\n" % (what, time.strftime("%F %T"), os.getpid()))
    tmp.rename(f)


def unmark(share: Path, m: str) -> None:
    if holder(share, m) == os.getpid():
        (share / ("gate.%s" % m)).unlink(missing_ok=True)


def wait_for(cond, what: str, until: float, every: int = 30) -> None:
    """Poll cond() (a reason to wait, or "") until it clears; Deadline at `until`."""
    said = None
    while True:
        why = cond()
        if not why:
            return
        if time.time() >= until:
            raise Deadline("%s: still waiting: %s" % (what, why))
        if why != said:
            say("waiting: %s" % why)
            said = why
        time.sleep(every)


TEST_AREA = (600, 100, 1360, 940)   # x, y, w, h: where the driver's app window opens and is resized (points)
COVER_TRIES = 12   # about four hours of a window nobody closes
COVER_WAIT_S = int(os.environ.get("SMOKE_COVER_WAIT_S", "1200"))   # then the job goes to the back of the queue, build kept
BANNER_COLUMN = 400   # points at the right of a display, where Notification Center shows its banners and its panel
NOT_IN_THE_WAY = {"Window Server", "Dock", "WindowManager", "Control Center", "SystemUIServer", "Spotlight", "TextInputMenuAgent"}
LIST_WINDOWS = """ObjC.import("CoreGraphics"); ObjC.import("Foundation");
var a = ObjC.castRefToObject($.CGWindowListCopyWindowInfo(1, 0)), o = [];
for (var i = 0; i < a.count; i++) { var w = ObjC.deepUnwrap(a.objectAtIndex(i)), b = w.kCGWindowBounds;
  o.push([w.kCGWindowOwnerName || "?", w.kCGWindowLayer, w.kCGWindowAlpha, b.X, b.Y, b.Width, b.Height]); }
JSON.stringify(o);"""


def screen_windows() -> list:
    """[[owner, layer, alpha, x, y, w, h]] of what is on screen, front to back; owner names need no permission."""
    try:
        r = subprocess.run(["osascript", "-l", "JavaScript", "-e", LIST_WINDOWS], capture_output=True, text=True, timeout=30)
        return json.loads(r.stdout) if r.returncode == 0 else []
    except (OSError, ValueError, subprocess.TimeoutExpired):
        return []   # the driver's own check still refuses to click through another window


def covered(windows: list) -> str:
    """Who covers the test area with a window an ordinary one cannot go in front of (a system dialog, a crash report), or "".
    Nobody here may click it away. Windows on the normal layer are no matter: the app comes to the front of those.
    For one banner Notification Center puts up a transparent window as large as the display (the Dock and the desktop have
    windows of that size too): only its right-hand column counts. hwdrive's own check leaves out layers from 20 up, so this one too."""
    x, y, w, h = TEST_AREA
    displays = [b for owner, _, _, *b in windows if owner in NOT_IN_THE_WAY]
    for owner, layer, alpha, bx, by, bw, bh in windows:
        if owner == "Notification Center" and [bx, by, bw, bh] in displays and bw > BANNER_COLUMN:
            bx, bw = bx + bw - BANNER_COLUMN, BANNER_COLUMN
        over = bx < x + w and bx + bw > x and by < y + h and by + bh > y
        if over and alpha > 0 and owner not in NOT_IN_THE_WAY and (layer > 0 or owner == "UserNotificationCenter"):
            return owner
    return ""


def cover_reason() -> str:
    who = covered(screen_windows())
    return "a window of %s covers the test area; not touched" % who if who else ""


class Covered(Exception):
    """Another program's window, or a person at the machine, is in the way: this is not the PR's failure."""


def clear_test_area(until: float) -> None:
    """Return when nothing covers the test area; Covered after COVER_WAIT_S."""
    try:
        wait_for(cover_reason, "test area", min(until, time.time() + COVER_WAIT_S))
    except Deadline as e:
        raise Covered(str(e)) from None


def dropped_checks(wt: Path, base: str, unknown: list) -> list:
    """Of the checks the PR's driver has not, those it had where the PR began and that the PR still lists in rw_smoke.txt:
    the PR took away a check it does not say it retires. A check newer than the PR is in neither."""
    def at(ref, path):
        r = subprocess.run(["git", "-C", str(wt), "show", "%s:%s" % (ref, path)], capture_output=True, text=True, timeout=30)
        return r.stdout if r.returncode == 0 else ""
    before, listed = at(base, "tools/real_window/driver.py"), at("HEAD", "scripts/gate/rw_smoke.txt").split()
    return [c for c in unknown if '"%s"' % c in before and c in listed]


def known_checks(wt: Path, checks: list) -> tuple[list, list]:
    """(checks this checkout's driver has, those it has not). The list comes from develop's rw_smoke.txt; a PR cut before a
    check was added has an older driver, which refuses the whole run (exit 2) on a name it does not know (#2228)."""
    text = (wt / "tools/real_window/driver.py").read_text(errors="replace")
    has = [c for c in checks if '"%s"' % c in text]
    if STARTUP_CHECK not in has:   # not a list we can read: the driver judges the names itself
        return checks, []
    return has, [c for c in checks if c not in has]


def window(a) -> int:
    from runner import hid_idle_s, load1
    from store import Store
    out, store = Path(a.out), Store()
    st = json.loads((out / "smoke.json").read_text())
    sha, checks, run_id = st["sha"], st["window"], st["run_id"]
    a.posted_sha = sha
    GROUP.clear()
    GROUP.update(st.get("group") or {})
    share = Path(os.environ.get("GATE_BUSY_DIR", "/Users/Shared/hiwave-ci"))
    qdir = Path(os.environ.get("GATE_QUEUE_DIR") or Path(os.environ.get("GATE_STATE_DIR", Path.home() / "repos/gate-state")) / "queue")
    me, what = os.getpid(), "smoke-rw #%s" % st["pr"]
    t_wait = time.time()
    until = t_wait + WINDOW_WAIT_S
    started = locked = False
    try:
        # Shared by default: the checks run beside lane and CI jobs. Emptying the machine first left 18 cores idle for
        # 19 minutes at a time with jobs queued (2026-12-21), and timing rows are report-only here anyway.
        # SMOKE_WINDOW_EXCLUSIVE=1 puts up gate.smoke, which new lane and CI jobs wait on, and waits for the lanes.
        exclusive = os.environ.get("SMOKE_WINDOW_EXCLUSIVE") == "1"
        load_max = store.load_max if exclusive else SHARED_LOAD_MAX
        clear_test_area(until)   # before any other wait: three minutes without input under a dialog are lost
        while True:   # re-check it names us: another taker may race
            wait_for(lambda: "a timed run or another smoke holds the machine" if timed_holds(share, me) else "", "marker", until)
            if not exclusive:
                break
            mark(share, "smoke", what)
            if holder(share, "smoke") == me and not timed_holds(share, me):
                break
            unmark(share, "smoke")
        busy = lambda: ("a timed run holds the machine" if timed_holds(share, me) else   # one may start while we wait
                 "lane jobs running: %s" % ",".join(lanes_running(qdir)) if exclusive and lanes_running(qdir) else
                 "the real-window lock is held" if store.lock.exists() else
                 "load %.1f >= %g" % (load1(), load_max) if load1() >= load_max else
                 "HID idle %d s < %d" % (hid_idle_s(), HID_IDLE_S) if hid_idle_s() < HID_IDLE_S else "")
        wait_for(busy, "drain", until)
        pf = subprocess.run([str(store.hwdrive_pre), "preflight"], capture_output=True, text=True, timeout=60).stdout
        try:
            pfj = json.loads(pf)
        except ValueError:
            pfj = {}
        if pfj.get("display_asleep") is not False or pfj.get("screen_locked") is not False:
            post(sha, "failure", "held: display asleep or screen locked; real window not run", a.post)
            return 3
        while True:
            clear_test_area(until)   # again: one may have come up during the wait
            wait_for(busy, "lock", until)
            try:
                store.lock.mkdir()
            except FileExistsError:   # another window took it first: wait again, it is not the PR's failure
                continue
            locked = True
            if not timed_holds(share, me):
                break
            locked = False
            store.lock.rmdir()   # a timed run started in between: it goes first
        t0, started = time.time(), True
        try:
            return run_window(a, out, st, store, checks, run_id, t_wait, t0)
        finally:
            locked = False
            store.lock.rmdir()
    except Covered as e:
        st["covered"], st["seen"] = st.get("covered", 0) + 1, st.get("seen") or "seen before that" in str(e)
        save(out, st)
        if st["covered"] > COVER_TRIES:
            post(sha, "failure", "held%s: %s (%d times)" % ("" if st["seen"] else ", no check failed", e, COVER_TRIES), a.post)
            return 3
        post(sha, "pending", "waiting: %s" % e, a.post)
        a.pr = st["pr"]
        return queue_window(a, out, st["covered"] + st.get("stopped", 0))   # at the back, with its build: the jobs that need no window go on meanwhile
    except (SystemExit, KeyboardInterrupt):
        if started:
            raise
        old = signal.signal(signal.SIGTERM, signal.SIG_IGN)   # a second one must not cut this short
        try:   # it only waited: nothing is known about the PR, and a group that is green so far stays together (g3, 2026-12-23)
            tries = st.get("covered", 0) + st.get("stopped", 0)
            now = qdir / ("%s-w%s.cmd" % (out.name, tries + 1 if tries else ""))
            st["stopped"], a.pr = st.get("stopped", 0) + 1, st["pr"]
            save(out, st)
            queue_window(a, out, tries + 1, now.stat().st_mtime if now.exists() else None)   # in its old place
            post(sha, "pending", "real window stopped while it waited, nothing had run; queued again", a.post)
        finally:
            signal.signal(signal.SIGTERM, old)
        return 0
    finally:
        if locked:   # taken, and stopped before the checks began
            store.lock.rmdir()
        unmark(share, "smoke")


def run_window(a, out: Path, st: dict, store, checks: list, run_id: str, t_wait: float, t0: float) -> int:
    from runner import hid_idle_s
    sha, failed, timing = st["sha"], [], []
    env = {**os.environ, "CARGO_TARGET_DIR": st["target"], "CARGO_INCREMENTAL": "0"}
    for i, args in enumerate(st.get("window_tests", [])):   # integration tests that open a window, built in the lane
        if not st.get("window_bins") and not Path(st["target"]).is_dir():   # cargo would build it all again, with the window held
            failed.append("window tests not run, their build is gone: %s" % args.split(" --test ", 1)[-1])
            continue
        cmd = ["bash", st["window_bins"][i]] if st.get("window_bins") else ["cargo", *shlex.split(args)]
        rc, secs = run(cmd, out / "logs" / ("window-test-%d.log" % i), Path(a.wt), env, DRIVER_S)
        n = tests_run(out / "logs" / ("window-test-%d.log" % i))
        say("window tests `%s` rc %d, %d tests in %s" % (args, rc, n, mins(secs)))
        if rc or n == 0:
            failed.append("window tests %s" % args.split(" --test ", 1)[-1])
        else:   # here is a display: a test that skips itself for want of one is no pass
            failed += parse.window_test_faults((out / "logs" / ("window-test-%d.log" % i)).read_text(errors="replace"),
                                               re.findall(r"--test (\S+)", args))
    if failed and (why := cover_reason()):   # one came up while they ran: that is not the PR's failure
        raise Covered("%s; seen before that: %s" % (why, "; ".join(failed)))
    if checks and st.get("window_tests") and hid_idle_s() < HID_IDLE_S:   # the driver's own guard asks for 30 s only
        if failed:   # a result, whoever is at the machine now: said at once, the driver's checks not run
            post(sha, "failure", "%s; then stopped: the machine is in use" % "; ".join(failed), a.post)
            return 1
        try:
            wait_for(lambda: "HID idle < %d s" % HID_IDLE_S if hid_idle_s() < HID_IDLE_S else "", "machine in use", time.time() + 600)
        except Deadline as e:
            raise Covered(str(e)) from None
    rw = out / ("rw-%s" % run_id)   # this run's own dir: an older result.json cannot be read as this run's
    checks, unknown = known_checks(Path(a.wt), checks) if checks else ([], [])
    if unknown:
        say("not in this PR's driver, not run: %s" % ",".join(unknown))
        gone = dropped_checks(Path(a.wt), st.get("base", ""), unknown)
        if gone:
            failed.append("the PR removes window checks its rw_smoke.txt still lists: %s" % ",".join(gone))
    if checks:
        shutil.rmtree(rw, ignore_errors=True)
        with open(out / "logs" / "rw.log", "w") as f:
            p = subprocess.Popen([sys.executable, "tools/real_window/driver.py", "--app", str(out / "bins/hiwave-th"),
                                  "--out", str(rw), "--checks", ",".join(checks)],
                                 cwd=str(a.wt), env={**os.environ, "HIWAVE_TEST_HOOKS": "1"}, stdout=f,
                                 stderr=subprocess.STDOUT, start_new_session=True)
            try:
                drc = p.wait(timeout=DRIVER_S)
            except subprocess.TimeoutExpired:
                drc = None
            finally:
                try:   # our own process group only: the driver and what it started
                    os.killpg(p.pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
    total = time.time() - st["start"]
    st["window_wait_s"], st["window_s"], st["total_s"] = round(t0 - t_wait), round(time.time() - t0), round(total)
    save(out, st)
    if checks:
        res = rw / "result.json"
        try:
            d = json.loads(res.read_text()) if res.stat().st_mtime >= t0 else None
        except (OSError, ValueError):
            d = None
        stop = re.search(r"STOP \(HID safety\): *(.*)", (out / "logs" / "rw.log").read_text(errors="replace"))
        if stop:   # the driver stopped itself: a person at the machine, or the app not in front (often the app's own fault)
            red = sorted({x.get("check") for x in (d or {}).get("assertions") or []
                          if x.get("status") == "FAIL" and x.get("kind") != "timing"})
            red = failed + (["real window FAIL " + ",".join(red)] if red else [])   # `failed`: window tests, before the driver
            panics = sorted(f.name for f in rw.glob("*.log") if "panicked at" in f.read_text(errors="replace"))
            if panics:   # a crashed app is not frontmost either, and an older driver writes no row for it
                red.append("app panicked: " + ",".join(panics))
            if red:   # checks failed before the stop: a result, not an interruption (#2116, 2026-12-21)
                post(sha, "failure", "%s; then stopped: %s" % ("; ".join(red), stop.group(1)[:60]), a.post)
                return 1
            if "window is over the point" in stop.group(1):   # only now: nothing failed and nothing panicked before it
                raise Covered("another program's window came over the test area: %s" % stop.group(1)[:100])
            post(sha, "failure", "held, no check failed: real window stopped: %s; not retried" % stop.group(1)[:80], a.post)
            return 3
        if drc is None:
            failed.append("driver timed out after %ds" % DRIVER_S)
        elif d is None:
            failed.append("no result.json from this run (driver rc %s)" % drc)
        else:
            ran = {x.get("check") for x in d.get("assertions") or []}
            missing = [c for c in checks if c not in ran]
            bad = [x for x in d.get("assertions") or [] if x.get("status") == "FAIL"]
            # The driver's kind "timing" rows: a measured time over its limit, written only when the action happened
            # (expect_timed). Report-only here: the smoke follows lane builds, not a quiet window; the tip gate judges them.
            timing = sorted({x.get("check") for x in bad if x.get("kind") == "timing"})
            fails = sorted({x.get("check") for x in bad if x.get("kind") != "timing"})
            for x in bad:
                if x.get("kind") == "timing":
                    say("REPORT-ONLY timing FAIL %s: %s (%s)" % (x.get("check"), x.get("name"), x.get("detail")))
            rc_unexplained = drc and not bad   # the driver exits 1 for any FAIL, timing ones included
            if fails or missing or (d.get("tally") or {}).get("NOT RUN") or rc_unexplained:
                failed.append("real window FAIL %s%s%s" % (",".join(fails) or "-", "; missing %s" % ",".join(missing) if missing else "",
                                                          "; driver rc %d" % drc if rc_unexplained else ""))
    note = settled_note(st.get("settled") or [])
    note += "; timing report-only: %s" % ",".join(timing) if timing else ""
    note += "; not in this PR's driver: %s" % ",".join(unknown) if unknown else ""
    if failed:
        post(sha, "failure", "%s (%s)%s" % ("; ".join(failed), mins(total), note), a.post)
        return 1
    post(sha, "success", "%d tests + startup%s green in %s%s; tip gate: %s" % (
        st.get("lane_tests", 0), " + RW smoke" if len(checks) > 1 else "", mins(total), note,
        ", ".join(st["plan"]["tip_gate"]) or "none"), a.post)
    return 0


def guarded(fn, a) -> int:
    """Any exception or deadline posts failure: the status never stays pending."""
    a.posted_sha, a.window_queued = None, False
    try:
        return fn(a)
    except BaseException as e:   # noqa: BLE001  (KeyboardInterrupt / SIGTERM too)
        old = signal.signal(signal.SIGTERM, signal.SIG_IGN)   # a second SIGTERM must not cut the stop short
        try:
            say("%s: %s" % (type(e).__name__, e))
            if getattr(a, "reds", None):
                a.reds.end()
            for line in stop_shards():
                say(line)
            if a.posted_sha:
                post(a.posted_sha, "failure", "smoke %s stopped: %s: %s" % (a.cmd, type(e).__name__, str(e)[:80]), a.post)
        finally:
            signal.signal(signal.SIGTERM, old)
        return 2
    finally:
        if not a.window_queued:   # the last phase of this run: its own checkout, target and binaries go
            for r in getattr(a, "remove_after", None) or []:
                shutil.rmtree(r, ignore_errors=True)
                say("removed %s" % r)


def stop_on_sigterm() -> None:
    signal.signal(signal.SIGTERM, lambda *_: (_ for _ in ()).throw(SystemExit("SIGTERM")))


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    ln = sub.add_parser("lane")
    who = ln.add_mutually_exclusive_group(required=True)
    who.add_argument("--pr", type=int)
    who.add_argument("--group", help="a group's file (group.py): develop plus its members, instead of one PR's head")
    ln.add_argument("--sha", help="stop unless pull/N/head is this commit")
    ln.add_argument("--wt", required=True, help="this job's own checkout")
    ln.add_argument("--out", required=True)
    ln.add_argument("--target", help="CARGO_TARGET_DIR (default <wt>/target)")
    ln.add_argument("--post", action="store_true", help="post the commit status (else print it only)")
    ln.add_argument("--lane-only", action="store_true", help="trial: stop after the lane phase, queue no window job")
    ln.add_argument("--remove-after", action="append", help="a path of this run's own to delete after its last phase")
    w = sub.add_parser("window")
    w.add_argument("--out", required=True)
    w.add_argument("--wt", required=True)
    w.add_argument("--post", action="store_true")
    w.add_argument("--remove-after", action="append", help="a path of this run's own to delete when it ends")
    tr = sub.add_parser("trim", help="a check whose window phase waits: keep what that needs, let its build go")
    tr.add_argument("--out", required=True)
    tr.add_argument("--wt", required=True)
    tr.add_argument("--remove-after", action="append", required=True, help="the build; nothing else is touched")
    pl = sub.add_parser("plan", help="print the plan for a PR's checkout without running anything")
    pl.add_argument("--wt", required=True)
    pl.add_argument("--base", required=True)
    pl.add_argument("--head", default="HEAD")
    pl.add_argument("--metadata", help="cargo metadata --format-version 1 --no-deps output")
    a = ap.parse_args(argv)
    if a.cmd == "plan":
        md = json.loads(Path(a.metadata).read_text()) if a.metadata else None
        print(json.dumps(paths.plan(paths.changed(Path(a.wt), a.base, a.head), Path(a.wt), metadata=md, revs=paths.span(Path(a.wt), a.base, a.head)), indent=1))
        return 0
    if a.cmd == "trim":   # never through guarded(): that removes every --remove-after path at the end
        return trim_waiting(a)
    stop_on_sigterm()
    return guarded(lane if a.cmd == "lane" else window, a)


if __name__ == "__main__":
    sys.modules["smoke"] = sys.modules["__main__"]   # group.py imports it by name: one GROUP, one Deadline
    sys.exit(main())
