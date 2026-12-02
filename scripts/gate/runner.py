"""Run machinery: the run directory, the times log, per-stage timing, load / lock / HID waits, commands.

Every stage gets one line in timing.jsonl:
    {"stage", "start", "end", "wall_s", "load_wait_s", "lock_wait_s", "hid_wait_s", "run_s", "rc"}
where run_s = wall_s minus the three waits, so a batch's time splits into "the machine was busy",
"another seat held the real window", "someone was at the keyboard" and "the gate itself".
times.txt carries the human-readable lines the alarm (alarm.py) watches.
"""
from __future__ import annotations

import json
import os
import shlex
import shutil
import subprocess
import time
from pathlib import Path

ALARM_WORDS = ("RED ", "STOP", "GATE DONE", "HELD", "INVALID", "NOTE-JUDGE")


def load1() -> float:
    try:
        return os.getloadavg()[0]
    except OSError:
        return 0.0


def hid_idle_s() -> int:
    """Seconds since the last keyboard / mouse input (macOS IOHIDSystem); a large number elsewhere."""
    try:
        out = subprocess.run(["ioreg", "-c", "IOHIDSystem"], capture_output=True, text=True, timeout=10).stdout
    except (OSError, subprocess.TimeoutExpired):
        return 1 << 30
    for line in out.splitlines():
        if "HIDIdleTime" in line:
            try:
                return int(line.split("=")[-1].strip()) // 1_000_000_000
            except ValueError:
                break
    return 1 << 30


def disk_free_gb(path: Path) -> int:
    return shutil.disk_usage(path).free // (1 << 30)


def prune_target(target: Path, older_than_s: float, log=lambda s: None) -> dict:
    """CLAUDE.md working rule 5 plus stale incremental state: delete target/debug/deps/*.o, and every
    target/debug/incremental/<crate-hash> dir not touched for `older_than_s`. Only when no cargo job runs
    in this checkout (the caller's job)."""
    deps, inc = target / "debug" / "deps", target / "debug" / "incremental"
    n_o = n_inc = 0
    if deps.is_dir():
        for p in deps.iterdir():
            if p.suffix == ".o":
                p.unlink(missing_ok=True)
                n_o += 1
    cut = time.time() - older_than_s
    if inc.is_dir():
        for p in inc.iterdir():
            try:
                if p.stat().st_mtime < cut:
                    shutil.rmtree(p, ignore_errors=True)
                    n_inc += 1
            except OSError:
                pass
    r = {"deps_o_deleted": n_o, "incremental_dirs_deleted": n_inc}
    log("prune %s: %s" % (target, r))
    return r


class Ctx:
    def __init__(self, batch, store, run_dir: Path, dry: bool = False):
        self.batch, self.store, self.dir, self.dry = batch, store, Path(run_dir), dry
        self.dir.mkdir(parents=True, exist_ok=True)
        (self.dir / "logs").mkdir(exist_ok=True)
        (self.dir / "bins").mkdir(exist_ok=True)
        self.times = self.dir / "times.txt"
        self.timing = self.dir / "timing.jsonl"
        self.state_path = self.dir / "state.json"
        self.wt = batch.worktree
        self._waits = {"load": 0.0, "lock": 0.0, "hid": 0.0}

    # ---- logging
    def log(self, msg: str, stamp: bool = True):
        line = ("[%s] %s" % (time.strftime("%H:%M:%S"), msg)) if stamp else ("  " + msg)
        with open(self.times, "a") as f:
            f.write(line + "\n")

    def note(self, msg: str):
        self.log(msg, stamp=False)

    # ---- state (which stages are done, for resume); bound to the config digest
    def state(self) -> dict:
        if self.state_path.exists():
            return json.loads(self.state_path.read_text())
        return {"config": self.batch.digest, "done": [], "results": {}}

    def save(self, st: dict):
        self.state_path.write_text(json.dumps(st, indent=1))

    @property
    def load_max(self) -> float:
        """The batch config's load_max, else the machine's (machine.toml), else 6."""
        return self.batch.load_max if self.batch.load_max is not None else self.store.load_max

    # ---- waits (each returns the seconds it waited and adds them to the current stage's split)
    def wait_lock(self, what: str) -> float:
        t0, said = time.time(), False
        while self.store.lock.exists():
            if not said:
                self.log("real-window lock held by another seat; waiting before %s" % what)
                said = True
            time.sleep(30)
        w = time.time() - t0
        self._waits["lock"] += w
        if said:
            self.log("real-window lock free after %ds (%s)" % (w, what))
        return w

    def wait_load(self, what: str, limit: float | None = None, cap_s: int = 3600) -> float:
        limit = limit or self.load_max
        t0 = time.time()
        while load1() >= limit:
            if time.time() - t0 >= cap_s:
                self.log("load gate (%s): %d min at load %.2f, STARTING ANYWAY" % (what, cap_s // 60, load1()))
                break
            time.sleep(30)
        w = time.time() - t0
        self._waits["load"] += w
        self.log("load gate (%s) ok: 1-min %.2f after %ds (< %g)" % (what, load1(), w, limit))
        return w

    def wait_hid(self, what: str) -> float:
        t0 = time.time()
        while hid_idle_s() < self.batch.hid_idle_s:
            time.sleep(30)
        w = time.time() - t0
        self._waits["hid"] += w
        self.log("HID idle >= %ds (%s) after %ds" % (self.batch.hid_idle_s, what, w))
        return w

    # ---- commands
    def sh(self, name: str, argv, cwd: Path | None = None, env: dict | None = None, timeout_s: int = 3600,
           wait: bool = True) -> int:
        """Run argv under the wall-clock limiter, output to logs/<name>.log; returns the exit code.
        Waits for the real-window lock and the load gate first (wait=False skips both)."""
        if wait:
            self.wait_lock(name)
            self.wait_load(name)
        log = self.dir / "logs" / (name + ".log")
        cmd = [str(self.store.wallclock), str(timeout_s), *map(str, argv)] if self.store.wallclock.exists() else list(map(str, argv))
        t0 = time.time()
        self.log("START %s load %.2f" % (name, load1()))
        if self.dry:
            log.write_text("DRY %s\n" % shlex.join(cmd))
            rc = 0
        else:
            with open(log, "w") as f:
                full = {**os.environ, **(env or {})}
                if self.store.path_suffix:  # machine.toml `path`: e.g. Homebrew and rustup over a non-login SSH shell.
                    # Appended, not prepended, so a stage's own PATH entries (the campaign's stub cargo) still win.
                    full["PATH"] = os.pathsep.join(p for p in [full.get("PATH", "")] + self.store.path_suffix if p)
                rc = subprocess.run(cmd, cwd=str(cwd or self.wt), env=full,
                                    stdout=f, stderr=subprocess.STDOUT).returncode
        self.log("END %s rc=%d wall=%ds load %.2f" % (name, rc, time.time() - t0, load1()))
        return rc

    def cargo(self, name: str, args: str, timeout_s: int = 3600, env: dict | None = None) -> int:
        return self.sh(name, ["nice", "-n", "19", self.store.cargo, *shlex.split(args)], timeout_s=timeout_s,
                       env={"CARGO_TARGET_DIR": str(self.wt / "target"), "CARGO_BUILD_JOBS": str(self.store.cargo_jobs), **(env or {})})

    def logtext(self, name: str) -> str:
        p = self.dir / "logs" / (name + ".log")
        return p.read_text(errors="replace") if p.exists() else ""

    # ---- one stage, timed
    def timed(self, stage: str, fn) -> bool:
        self._waits = {"load": 0.0, "lock": 0.0, "hid": 0.0, "linux": 0.0}
        t0 = time.time()
        try:
            ok = bool(fn(self))
        except Exception as e:  # a crash in the gate tool is a red, with its reason
            self.note("%s raised %s: %s" % (stage, type(e).__name__, e))
            ok = False
        t1 = time.time()
        w = self._waits
        rec = {"stage": stage, "start": round(t0), "end": round(t1), "wall_s": round(t1 - t0, 1),
               "load_wait_s": round(w["load"], 1), "lock_wait_s": round(w["lock"], 1), "hid_wait_s": round(w["hid"], 1),
               "linux_wait_s": round(w.get("linux", 0.0), 1),
               "run_s": round(t1 - t0 - sum(w.values()), 1), "rc": 0 if ok else 1}
        with open(self.timing, "a") as f:
            f.write(json.dumps(rec) + "\n")
        return ok


def timing_summary(run_dir: Path) -> str:
    p = Path(run_dir) / "timing.jsonl"
    if not p.exists():
        return "no timing.jsonl in %s" % run_dir
    recs = [json.loads(line) for line in p.read_text().splitlines() if line.strip()]
    keys = ("wall_s", "run_s", "load_wait_s", "lock_wait_s", "hid_wait_s", "linux_wait_s")  # linux: the Linux verdict wait
    tot = {k: sum(r.get(k, 0) for r in recs) for k in keys}
    lines = ["%-28s %8s %8s %8s %8s %8s %8s %3s" % ("stage", "wall", "run", "load", "lock", "hid", "linux", "rc")]
    for r in sorted(recs, key=lambda r: -r["wall_s"]):
        lines.append("%-28s %8.0f %8.0f %8.0f %8.0f %8.0f %8.0f %3d" % ((r["stage"],) + tuple(r.get(k, 0) for k in keys) + (r["rc"],)))
    lines.append("%-28s %8.0f %8.0f %8.0f %8.0f %8.0f %8.0f" % (("TOTAL",) + tuple(tot[k] for k in keys)))
    return "\n".join(lines)
