#!/usr/bin/env python3
"""The pre-merge smoke (review/gate redesign, 2026-12-21): the one required per-PR check, target <= 15 min on Aftermath.

It reads paths.toml (paths.py) for what the PR's diff can affect and runs only the smoke's part of it:
  suites      `cargo test` for each touched crate (rustkit-engine: only the touched test modules, see paths.toml)
  startup     the app starts in a real window (driver check a2_chrome_boots)
  realwindow  the real-window SMOKE set (rw_smoke.txt)
Board, campaign, WPT, test262, JS suites and the replay pair are listed for the scheduled tip gate, not run here.
The result goes to the PR head as the GitHub commit status `aftermath-smoke` (pending, then success / failure /
error). A docs, scripts or tests-only PR gets success at once.

Two phases, because the real window must never share the parallel lanes:
  smoke.py lane   --pr N --wt DIR --out DIR [--target DIR] [--post]
      a LANE job ($GATE_QUEUE_DIR/lanes): fetch the PR head into its own checkout, build, run the suites; when the
      plan needs the window, queue `smoke.py window` as a SERIAL job ($GATE_QUEUE_DIR/<name>.cmd) and leave the
      status pending; otherwise post the result.
  smoke.py window --out DIR [--post]
      the SERIAL job: waits until no timed run holds or waits for the machine (gate.busy / gate.handed), the
      real-window lock is free, the load is under the machine's limit and the HID has been idle 180 s; checks the
      display is awake and unlocked (hwdrive-pre; never wakes it, never clicks a dialog); takes the lock, runs the
      driver on the checks, releases the lock, posts the result. A FAIL or NOT RUN is a failure; a hold is `error`.
"""
from __future__ import annotations

import argparse
import json
import os
import shlex
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import paths  # noqa: E402

REPO_SLUG = os.environ.get("SMOKE_REPO", "hiwavebrowser/hiwave-macos")
CONTEXT = "aftermath-smoke"
STARTUP_CHECK = "a2_chrome_boots"
HID_IDLE_S = 180
DISK_FLOOR_GB = int(os.environ.get("SMOKE_DISK_FLOOR_GB", "150"))
# The dev profile shares its build with the suites' (deps are opt-level 2); SMOKE_APP_PROFILE=parity for opt 3.
APP_PROFILE = os.environ.get("SMOKE_APP_PROFILE", "dev")
APP_BUILD = "build --profile %s -p hiwave-app --features rustkit,test-hooks" % APP_PROFILE


def say(msg: str) -> None:
    print("[%s] %s" % (time.strftime("%H:%M:%S"), msg), flush=True)


def git(wt: Path, *args, check=True) -> str:
    return subprocess.run(["git", "-C", str(wt), *args], capture_output=True, text=True, check=check).stdout.strip()


def post(sha: str, state: str, desc: str, enabled: bool) -> None:
    """The `aftermath-smoke` commit status on the PR head (description cut to GitHub's 140 characters)."""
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
    t0 = time.time()
    with open(log, "w") as f:
        rc = subprocess.run(wallclock(timeout_s, cmd), cwd=str(cwd), env=env, stdout=f, stderr=subprocess.STDOUT).returncode
    return rc, time.time() - t0


def mins(s: float) -> str:
    return "%dm%02ds" % (s // 60, s % 60)


def save(out: Path, st: dict) -> None:
    (out / "smoke.json").write_text(json.dumps(st, indent=1))


# ------------------------------------------------------------------ lane phase

def lane(a) -> int:
    t0 = time.time()
    wt, out = Path(a.wt), Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    (out / "logs").mkdir(exist_ok=True)
    git(wt, "fetch", "-q", "origin", "+develop:refs/remotes/origin/develop")
    git(wt, "fetch", "-q", "origin", "pull/%d/head" % a.pr)   # alone, so FETCH_HEAD is the PR head
    sha = git(wt, "rev-parse", "FETCH_HEAD")
    if a.sha and a.sha != sha:
        say("pull/%d/head is %s, not the asked %s: stopping" % (a.pr, sha[:8], a.sha[:8]))
        return 2
    git(wt, "checkout", "-q", "--detach", sha)
    base = git(wt, "merge-base", "origin/develop", sha)
    st = {"pr": a.pr, "sha": sha, "base": base, "start": t0, "results": []}
    post(sha, "pending", "running: build and suites", a.post)
    pl = paths.plan(paths.changed(wt, base, sha), wt)
    st["plan"] = {k: pl[k] for k in ("stages", "smoke", "tip_gate", "suites")}
    save(out, st)
    say("plan: smoke %s; tip gate %s; suites %s" % (pl["smoke"], pl["tip_gate"], [s["crate"] for s in pl["suites"]]))
    if not pl["smoke"]:
        post(sha, "success", "CI only (docs/scripts/tests paths); tip gate: %s" % (", ".join(pl["tip_gate"]) or "none"), a.post)
        return 0
    free = shutil.disk_usage(wt).free // (1 << 30)
    if free < DISK_FLOOR_GB:
        post(sha, "error", "not run: %d GB free < %d" % (free, DISK_FLOOR_GB), a.post)
        return 2
    env = {**os.environ, "CARGO_TARGET_DIR": str(a.target or wt / "target"), "CARGO_INCREMENTAL": "0"}
    if os.environ.get("SMOKE_CARGO_JOBS"):
        env["CARGO_BUILD_JOBS"] = os.environ["SMOKE_CARGO_JOBS"]
    window = [c for c in ("startup", "realwindow") if c in pl["smoke"]]
    steps = []
    if window:
        steps.append(("app", shlex.split(APP_BUILD), 2400))
    for s in pl["suites"]:
        cmd = shlex.split(s["args"]) + (["--"] + s["filters"] if s["filters"] else [])
        steps.append(("test-%s" % s["crate"], cmd, 2400))
    failed = []
    for name, cmd, limit in steps:
        rc, secs = run(["nice", "-n", "10", "cargo", *cmd], out / "logs" / (name + ".log"), wt, env, limit)
        st["results"].append({"step": name, "cmd": " ".join(cmd), "rc": rc, "wall_s": round(secs)})
        save(out, st)
        say("%s rc %d in %s" % (name, rc, mins(secs)))
        if rc:
            failed.append(name)
    if failed:
        post(sha, "failure", "FAIL %s (%s)" % (", ".join(failed), mins(time.time() - t0)), a.post)
        return 1
    if not window:
        post(sha, "success", "suites %s green in %s; tip gate: %s" % (
            ",".join(s["crate"] for s in pl["suites"]), mins(time.time() - t0), ", ".join(pl["tip_gate"]) or "none"), a.post)
        return 0
    bins = out / "bins"
    bins.mkdir(exist_ok=True)
    shutil.copy2(Path(env["CARGO_TARGET_DIR"]) / ("debug" if APP_PROFILE == "dev" else APP_PROFILE) / "hiwave", bins / "hiwave-th")
    st["window"] = [STARTUP_CHECK] + (rw_smoke_checks() if "realwindow" in window else [])
    st["lane_s"] = round(time.time() - t0)
    save(out, st)
    post(sha, "pending", "suites green in %s; real window queued" % mins(st["lane_s"]), a.post)
    return queue_window(a, out)


def rw_smoke_checks() -> list[str]:
    return [l.split()[0] for l in (HERE / "rw_smoke.txt").read_text().splitlines() if l.strip() and not l.startswith("#")]


def queue_window(a, out: Path) -> int:
    """The window phase as a serial-queue job: the real window never runs in a lane."""
    q = Path(os.environ.get("GATE_QUEUE_DIR") or Path(os.environ.get("GATE_STATE_DIR", Path.home() / "repos/gate-state")) / "queue")
    name = "%s-w" % out.name
    body = "#!/bin/bash\n# %s: the pre-merge smoke's real-window phase for #%d (scripts/gate/smoke.py)\n" % (name, a.pr)
    body += "export PATH=%s\n" % shlex.quote(os.environ.get("PATH", ""))
    body += "cd %s && %s %s window --out %s --wt %s%s\n" % (
        shlex.quote(str(a.wt)), shlex.quote(sys.executable), shlex.quote(str(HERE / "smoke.py")),
        shlex.quote(str(out)), shlex.quote(str(a.wt)), " --post" if a.post else "")
    tmp = q / (name + ".cmd.tmp")
    tmp.write_text(body)
    tmp.rename(q / (name + ".cmd"))
    say("queued the window phase as serial job %s" % name)
    return 0


# ------------------------------------------------------------------ window phase (serial queue)

def timed_holds(share: Path) -> bool:
    """A live timed run holds or waits for the machine (gate_busy.sh's gate.busy / gate.handed)."""
    for m in ("busy", "handed"):
        try:
            last = (share / ("gate.%s" % m)).read_text().split()
        except OSError:
            continue
        if len(last) >= 2 and last[-2] == "pid" and last[-1].isdigit():
            try:
                os.kill(int(last[-1]), 0)
                return True
            except OSError:
                pass
    return False


def window(a) -> int:
    from runner import hid_idle_s, load1
    from store import Store
    out, store = Path(a.out), Store()
    st = json.loads((out / "smoke.json").read_text())
    sha, checks = st["sha"], st["window"]
    share = Path(os.environ.get("GATE_BUSY_DIR", "/Users/Shared/hiwave-ci"))
    t_wait = time.time()
    while True:
        why = ("a timed run holds the machine" if timed_holds(share) else
               "the real-window lock is held" if store.lock.exists() else
               "load %.1f >= %g" % (load1(), store.load_max) if load1() >= store.load_max else
               "HID idle %d s < %d" % (hid_idle_s(), HID_IDLE_S) if hid_idle_s() < HID_IDLE_S else "")
        if not why:
            break
        say("waiting: %s" % why)
        time.sleep(30)
    pf = subprocess.run([str(store.hwdrive_pre), "preflight"], capture_output=True, text=True).stdout
    try:
        pfj = json.loads(pf)
    except ValueError:
        pfj = {}
    if pfj.get("display_asleep") is not False or pfj.get("screen_locked") is not False:
        post(sha, "error", "held: display asleep or screen locked; real window not run", a.post)
        return 3
    try:
        store.lock.mkdir()
    except FileExistsError:
        return window(a)
    t0 = time.time()
    rw = out / "rw"
    try:
        with open(out / "logs" / "rw.log", "w") as f:
            p = subprocess.Popen([sys.executable, "tools/real_window/driver.py", "--app", str(out / "bins/hiwave-th"),
                                  "--out", str(rw), "--checks", ",".join(checks)],
                                 cwd=str(a.wt), env={**os.environ, "HIWAVE_TEST_HOOKS": "1"}, stdout=f,
                                 stderr=subprocess.STDOUT, start_new_session=True)
            try:
                p.wait(timeout=1800)
            finally:
                try:   # our own process group only: the driver and what it started
                    os.killpg(p.pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
    finally:
        store.lock.rmdir()
    total = time.time() - st["start"]
    st["window_wait_s"], st["window_s"], st["total_s"] = round(t0 - t_wait), round(time.time() - t0), round(total)
    save(out, st)
    if "STOP (HID safety)" in (out / "logs" / "rw.log").read_text(errors="replace"):
        post(sha, "error", "held: someone used the machine during the real window; not retried", a.post)
        return 3
    try:
        d = json.loads((rw / "result.json").read_text())
    except (OSError, ValueError):
        post(sha, "failure", "real window: no result.json (%s)" % mins(total), a.post)
        return 1
    tally = d.get("tally") or {}
    ran = {x.get("check") for x in d.get("assertions") or []}
    missing = [c for c in checks if c not in ran]
    fails = sorted({x.get("check") for x in d.get("assertions") or [] if x.get("status") == "FAIL"})
    if fails or missing or tally.get("NOT RUN"):
        post(sha, "failure", "real window FAIL %s%s (%s)" % (",".join(fails) or "-",
             "; missing %s" % ",".join(missing) if missing else "", mins(total)), a.post)
        return 1
    post(sha, "success", "suites + startup%s green in %s; tip gate: %s" % (
        " + RW smoke" if len(checks) > 1 else "", mins(total), ", ".join(st["plan"]["tip_gate"]) or "none"), a.post)
    return 0


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    ln = sub.add_parser("lane")
    ln.add_argument("--pr", type=int, required=True)
    ln.add_argument("--sha", help="stop unless pull/N/head is this commit")
    ln.add_argument("--wt", required=True, help="this job's own checkout")
    ln.add_argument("--out", required=True)
    ln.add_argument("--target", help="CARGO_TARGET_DIR (default <wt>/target)")
    ln.add_argument("--post", action="store_true", help="post the commit status (else print it only)")
    w = sub.add_parser("window")
    w.add_argument("--out", required=True)
    w.add_argument("--wt", required=True)
    w.add_argument("--post", action="store_true")
    pl = sub.add_parser("plan", help="print the plan for a PR's checkout without running anything")
    pl.add_argument("--wt", required=True)
    pl.add_argument("--base", required=True)
    pl.add_argument("--head", default="HEAD")
    a = ap.parse_args(argv)
    if a.cmd == "plan":
        print(json.dumps(paths.plan(paths.changed(Path(a.wt), a.base, a.head), Path(a.wt)), indent=1))
        return 0
    return lane(a) if a.cmd == "lane" else window(a)


if __name__ == "__main__":
    sys.exit(main())
