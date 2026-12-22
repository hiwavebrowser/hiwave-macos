#!/usr/bin/env python3
"""What the lanes runner cleans up when a job ends, so no job script has to (aftermath_lanes.sh `finish`).

    cleanup.py job NAME START_EPOCH     after lane job NAME (its script now in done/), whatever its result: each cargo
        target the job used loses its *.o files and all but the newest KEEP_BINS builds of each test binary
    cleanup.py sweep [--dry-run]        hourly: a target idle for DISK_TARGET_IDLE_MIN (limits.env) that no queued, running
        or parked job names is deleted whole. Not at the job's end: the next job on it is often queued minutes later

A target is a directory under $GATE_ARTIFACT_DIR (at most DEPTH down) that holds cargo's CACHEDIR.TAG or .rustc_info.json.
"Used by the job": the job's script names it and it changed after the job began. "Named": the script holds its path, or its
checkout's, after its own variables are filled in, or just its folder name. When a script cannot be read for sure, the
answer is "named", so the target stays; the hourly sweep deals with what is left.

Never touched: a target with a live process in or naming it, or with a file open; one on the KEEP list; one with a valid
keep file. A job that needs its target longer than that, with no next job queued, writes <target>/KEEP:
    2026-12-22T09:00 why it is needed
It holds until then, at most KEEP_MAX_H after it was written. A deletion renames the target first, looks at the queue once
more and puts it back if a job named it meanwhile. Each deletion is logged with its size: $GATE_STATE_DIR/cleanup.log.
"""
from __future__ import annotations

import argparse
import fcntl
import os
import re
import shutil
import subprocess
import sys
import time
from datetime import datetime
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import limits  # noqa: E402

DEPTH = 3
KEEP_BINS = 3          # a crate's test binary has a few live variants (features, lib and bin of one name)
KEEP_MAX_H = 12
STAMP = ".last-job"    # touched when a job that names the target ends: running a built test leaves no other trace
KEEP = {"tipgate-wt", "periodic-wt"}   # standing checkouts with their own schedule (tip.py)
BIN = re.compile(r"^(\w+)-[0-9a-f]{16}$")


def state_dir() -> Path:
    return Path(os.environ.get("GATE_STATE_DIR") or Path.home() / "repos/gate-state")


def artifacts() -> Path:
    return Path(os.environ.get("GATE_ARTIFACT_DIR") or state_dir() / "artifacts")


def queue() -> Path:
    return Path(os.environ.get("GATE_QUEUE_DIR") or state_dir() / "queue")


def log(msg: str) -> None:
    line = "[%s] %s" % (time.strftime("%F %T"), msg)
    print(line, flush=True)
    with open(state_dir() / "cleanup.log", "a") as f:
        f.write(line + "\n")


# ---------------------------------------------------------------- which job names which target

ASSIGN = re.compile(r"""(?:^|[\s;&|(])([A-Za-z_]\w*)=("[^"\n]*"|'[^'\n]*'|[^\s;&|()]*)""")


def expand(text: str, name: str = "") -> str:
    """The script with its variables filled in from its own assignments and the runner's. Every value a name is given
    counts (a script may assign it twice): a line is repeated for each, so a path is found whichever one held."""
    env = {"HOME": [str(Path.home())], "GATE_STATE_DIR": [str(state_dir())], "GATE_ARTIFACT_DIR": [str(artifacts())],
           "GATE_QUEUE_DIR": [str(queue())], "LANE_SLOT": [str(i) for i in range(1, 11)]}

    def fill(s: str, depth: int = 0) -> list[str]:
        m = re.search(r"\$(?:\{(\w+)(?::?-([^}]*))?\}|(\w+))", s)
        if not m or depth > 8:
            return [s]
        vals = env.get(m.group(1) or m.group(3)) or ([m.group(2)] if m.group(2) else ["\0"])   # \0: not known
        out = []
        for v in vals[:12]:
            out += fill(s[:m.start()] + v + s[m.end():], depth + 1)
        return out[:200]
    lines = []
    for line in text.splitlines():
        for k, v in ASSIGN.findall(line):
            got = [re.sub(r"^~(?=/|$)", str(Path.home()), x.strip("\"'")) for x in fill(v)]
            env.setdefault(k, [])
            env[k] = (env[k] + [g for g in got if g not in env[k]])[-12:]
        lines += fill(line)
    return "\n".join(lines).replace("~/", str(Path.home()) + "/")


def names(script: str, target: Path, sure: bool = False) -> bool:
    """Whether an expanded script names this target: its path or its checkout's as a whole word. Unless `sure`, also its
    folder's name alone, or a target path that starts with a variable nobody could fill in and ends as this one does."""
    low = re.sub(r"/+", "/", script).lower()   # the disk ignores case: ~/Repos is ~/repos
    owner = target.parent if target.name == "target" else target
    for p in {target, owner}:
        if re.search(re.escape(str(p).lower()) + r"(?![\w.-])", low):
            return True
    if sure:
        return False
    path = str(target).lower()
    for m in re.finditer(r"(cargo_target_dir=|--target(?:-dir)?[ =])?[\"']?([^\s\"';]*\0[^\s\"';]*)", low):
        tail = m.group(2).rsplit("\0", 1)[1].rstrip("/")
        if (m.group(1) or "target" in tail) and path.endswith(tail):
            return True
    word = owner.name if owner != artifacts() else target.name
    return bool(re.search(r"(?<![\w.-])" + re.escape(word.lower()) + r"(?![\w.-])", low))


def scripts(but: str = "") -> dict[str, str]:
    """{job: expanded script} of every job queued, running or parked, in both queues; never done/."""
    q, out = queue(), {}
    for d in (q, q / "lanes", q / "lanes" / "running"):
        for f in sorted(d.glob("*.cmd")) + sorted(d.glob("*.cmd.tmp")) + sorted(d.glob("*.cmd.parked")):
            if f.name.split(".cmd")[0] == but:
                continue
            try:
                out[f.name] = expand(f.read_text(errors="replace"))
            except FileNotFoundError:
                continue   # it moved on: started (read again in running/) or done
    return out


# ---------------------------------------------------------------- targets and what protects them

def is_target(p: Path) -> bool:
    return p.is_dir() and not p.is_symlink() and ((p / "CACHEDIR.TAG").exists() or (p / ".rustc_info.json").exists())


def targets(root: Path | None = None) -> list[Path]:
    """The cargo targets under artifacts/, never through a symlink and never inside another target."""
    out = []

    def walk(d: Path, depth: int) -> None:
        for p in sorted(d.iterdir()):
            if p.is_symlink() or not p.is_dir():
                continue
            if is_target(p):
                out.append(p)
            elif depth < DEPTH and p.name not in (".git", "node_modules"):
                try:
                    walk(p, depth + 1)
                except OSError:
                    continue
    root = root or artifacts()
    if root.is_dir():
        walk(root, 1)
    return out


def keep_reason(target: Path, now: float | None = None) -> str | None:
    """Why this target must stay whatever the queue says, or None."""
    now = now or time.time()
    if {target.name, target.parent.name} & KEEP:
        return "on the keep list"
    f = target / "KEEP"
    try:
        when, _, why = f.read_text(errors="replace").strip().partition(" ")
        until = min(datetime.fromisoformat(when).timestamp(), f.stat().st_mtime + KEEP_MAX_H * 3600)
    except FileNotFoundError:
        return None
    except (OSError, ValueError):   # unreadable: the longest it could have asked for
        until, why = f.stat().st_mtime + KEEP_MAX_H * 3600, "(no expiry given)"
    return "KEEP until %s: %s" % (time.strftime("%H:%M", time.localtime(until)), why[:80]) if now < until else None


def in_use(target: Path) -> str | None:
    """A live process whose arguments, environment or folder name the target, or a file open in it. A check that fails
    counts as in use. macOS hides the environment of its own binaries (bash, sleep), so the scripts are read too."""
    owner = target.parent if target.name == "target" else target
    pat = re.compile("|".join(re.escape(str(p).lower()) + r"(?![\w.-])" for p in {target, owner}))
    try:
        ps = subprocess.run(["ps", "-Eww", "-axo", "pid=,command="], capture_output=True, text=True, errors="replace")
        ls = subprocess.run(["lsof", "-nP", "-Fpn"], capture_output=True, text=True, errors="replace")
    except OSError:   # not installed
        return "the process or open-file check failed"
    if ps.returncode or len(ls.stdout) < 100:
        return "the process or open-file check failed"
    me = {str(os.getpid()), str(os.getppid())}
    for line in ps.stdout.splitlines():
        pid, _, rest = line.strip().partition(" ")
        if pid not in me and pat.search(rest.lower()):
            return "process %s" % pid
    pid = "?"
    for line in ls.stdout.splitlines():
        if line.startswith("p"):
            pid = line[1:]
        elif line.startswith("n") and pid not in me and pat.search(line[1:].lower()):
            return "open in process %s" % pid
    return None


def size_mb(p: Path) -> int:
    out = subprocess.run(["du", "-sk", str(p)], capture_output=True, text=True).stdout.split()
    return int(out[0]) // 1024 if out else 0


def last_built(target: Path) -> float:
    """When cargo last built here: it writes one of these in every build that does something."""
    marks = [target, target / ".rustc_info.json"] + [target / p / f for p in ("debug", "release", "parity") for f in (".cargo-lock", "deps", ".fingerprint")]
    return max(m.stat().st_mtime for m in marks if m.exists())


def last_used(target: Path) -> float:
    s = target / STAMP
    return max(last_built(target), s.stat().st_mtime if s.exists() else 0)


# ---------------------------------------------------------------- the two cleanups

def trim(target: Path) -> tuple[int, int]:
    """(files, MB) removed: every *.o in deps/, and test binaries behind the newest KEEP_BINS of their name."""
    n = b = 0
    for prof in sorted(p for p in target.iterdir() if (p / "deps").is_dir() and not p.is_symlink()):
        bins, gone = {}, []
        for f in (prof / "deps").iterdir():
            m = BIN.match(f.name)
            if f.suffix == ".o":
                gone.append(f)
            elif m and f.is_file():
                bins.setdefault(m.group(1), []).append(f)
        for fs in bins.values():
            gone += sorted(fs, key=lambda f: f.stat().st_mtime, reverse=True)[KEEP_BINS:]
        for f in gone:
            try:
                b += f.stat().st_blocks * 512
                f.unlink()
                n += 1
            except FileNotFoundError:
                continue
    return n, b >> 20


def delete(target: Path, why: str) -> bool:
    """Delete one target under artifacts/: renamed first, so no job can start on a half-deleted one; the queue is read once
    more after the rename, and a job that named it meanwhile gets it back."""
    root = artifacts().resolve()
    if root not in target.resolve().parents or target.is_symlink() or not is_target(target):
        log("REFUSED %s: not a cargo target under %s" % (target, root))
        return False
    mb = size_mb(target)
    aside = target.with_name(target.name + ".deleting-%d" % os.getpid())
    target.rename(aside)
    claimed = next((j for j, s in scripts().items() if names(s, target)), None)
    if claimed and not target.exists():
        aside.rename(target)
        log("KEPT %s: %s named it just now" % (target, claimed))
        return False
    shutil.rmtree(aside, ignore_errors=True)
    log("DELETED %d MB %s (%s)" % (mb, target, why))
    return True


def after_job(name: str, start: float) -> int:
    try:
        script = expand((queue() / "done" / (name + ".cmd")).read_text(errors="replace"))
    except OSError as e:
        log("%s: script not readable (%s): nothing cleaned" % (name, type(e).__name__))
        return 0
    with open(state_dir() / "cleanup.lock", "w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        for t in targets():
            if not names(script, t, sure=True):
                continue
            built = last_built(t) >= start
            (t / STAMP).write_text(name + "\n")
            if not built:
                continue
            running = next((j for j, s in scripts(but=name).items() if (queue() / "lanes" / "running" / j).exists() and names(s, t)), None)
            busy = running and running + " is running on it" or in_use(t)
            if busy:
                log("%s: %s left alone (%s)" % (name, t, busy))
                continue
            n, mb = trim(t)
            log("%s: trimmed %d MB (%d files) from %s" % (name, mb, n, t))
    return 0


def sweep(dry: bool = False) -> int:
    idle = limits.get("DISK_TARGET_IDLE_MIN")
    with open(state_dir() / "cleanup.lock", "w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        for t in targets():
            age = (time.time() - last_used(t)) / 60
            why = "used %d min ago" % age if age < idle else \
                next((j + " names it" for j, s in scripts().items() if names(s, t)), None) or keep_reason(t) or in_use(t)
            if why or dry:
                print("%s %s (%s)" % ("keep" if why else "would delete %d MB" % size_mb(t), t, why or "idle %d min" % age))
            else:
                delete(t, "idle %d min, no job names it" % age)
    return 0


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    j = sub.add_parser("job")
    j.add_argument("name")
    j.add_argument("start", type=float)
    sub.add_parser("sweep").add_argument("--dry-run", action="store_true")
    a = ap.parse_args(argv)
    if a.cmd == "sweep":
        return sweep(a.dry_run)
    return after_job(a.name, a.start)


if __name__ == "__main__":
    sys.exit(main())
