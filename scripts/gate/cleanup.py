#!/usr/bin/env python3
"""What the lanes runner cleans up when a job ends, so no job script has to (aftermath_lanes.sh `finish`).

    cleanup.py job NAME START_EPOCH     after lane job NAME (its script now in done/), whatever its result: each cargo
        target the job used loses its *.o files and all but the newest KEEP_BINS builds of each test binary
    cleanup.py sweep [--dry-run]        hourly: a target idle for DISK_TARGET_IDLE_MIN (limits.env) that no queued, running
        or parked job names is deleted whole. Not at the job's end: the next job on it is often queued minutes later. Then the
        budget (DISK_TARGETS_MAX_GB together, DISK_SWEEP_FREE_GB free) for targets in other checkouts idle for
        OUTSIDE_IDLE_H; then gate runs, saved baselines and job logs older than OLD_DAYS. Exit 1 when any part failed
    cleanup.py daily                    one line for the daily report

A target is a directory under $GATE_ARTIFACT_DIR (at most DEPTH down) that holds cargo's CACHEDIR.TAG or .rustc_info.json
and neither .git nor Cargo.toml: a checkout is never one.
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
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import time
from datetime import datetime
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import limits  # noqa: E402

DEPTH = 3
LEFT = re.compile(r"\.deleting-(\d+)$")   # a target renamed for deletion by that process
KEEP_BINS = 3          # a crate's test binary has a few live variants (features, lib and bin of one name)
KEEP_MAX_H = 12
STAMP = ".last-job"    # touched when a job that names the target ends: running a built test leaves no other trace
KEEP = {"tipgate-wt", "periodic-wt"}   # standing checkouts with their own schedule (tip.py)
BIN = re.compile(r"^(\w+)-[0-9a-f]{16}$")
FULL_CHECK = re.compile(r"^smk-(?:pr(\d+)-([0-9a-f]{8})|g\w+-[0-9a-f]{8})-target$")   # what the full check names its build folder
OLD_HEAD = ".old-head"   # the poller saw that the PR has a newer head, or is closed: nobody will build here again
SWEEP_JOB = "com.hiwave.disk-sweep"
EARLY_GAP_MIN = 15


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

ASSIGN = re.compile(r"""(?:^|[\s;&|(])([A-Za-z_]\w*\+?)=("[^"\n]*"|'[^'\n]*'|[^\s;&|()]*)""")


LOOP = re.compile(r"(?:^|[\s;&|(])for\s+([A-Za-z_]\w*)\s+in\s+([^;\n]*)")
MOST_VALUES = 12
LOADS = re.compile(r"""(?:^|[\s;&|(])(?:\.|source|bash|sh)\s+["']?(/[^\s"';&|]+\.sh)(?![\w.])""")
MOST_FILES, MOST_BYTES = 20, 200_000
UNREAD: set[str] = set()   # scripts a job loads that were not read: too many, too big, or a name only the shell knows


def loop_words(words: str) -> list[str]:
    """What a `for` gives its variable; \\0 stands for what only the shell knows (a command's output, the * of a pattern)."""
    if re.search(r"[`\\{]|\$\(|\$@|\$\*", words):
        return ["\0"]
    return [re.sub(r"[*?\[].*?(?=[-./]|$)", "\0", w) for w in words.split()]


def expand(text: str, name: str = "") -> str:
    """The script with its variables filled in from its own assignments, its `for` loops and the runner's. Every value a
    name is given counts (a script may assign it twice): a line is repeated for each, so a path is found whichever one
    held. A name with more than MOST_VALUES counts as not known, which holds more folders, never fewer. A script it loads
    or runs as `. /x.sh`, `source`, `bash` or `sh` is read at that place, with the names given so far; one that cannot be
    read is noted in UNREAD."""
    env = {"HOME": [str(Path.home())], "GATE_STATE_DIR": [str(state_dir())], "GATE_ARTIFACT_DIR": [str(artifacts())],
           "GATE_QUEUE_DIR": [str(queue())], "LANE_SLOT": [str(i) for i in range(1, 11)]}

    def fill(s: str, depth: int = 0) -> list[str]:
        m = re.search(r"\$(?:\{(\w+)(?::?-([^}]*))?\}|(\w+))", s)
        if not m or depth > 8:
            return [s]
        vals = env.get(m.group(1) or m.group(3)) or ([m.group(2)] if m.group(2) else ["\0"])   # \0: not known
        out = []
        for v in vals if len(vals) <= MOST_VALUES else ["\0"]:
            out += fill(s[:m.start()] + v + s[m.end():], depth + 1)
        return out[:200]
    lines, todo, seen = [], text.splitlines()[::-1], set()
    while todo:
        line = todo.pop()
        for m in sorted([*ASSIGN.finditer(line), *LOOP.finditer(line)], key=lambda m: m.start()):   # in the order they stand
            k, v = m.groups()
            got = fill(v)
            if m.re is ASSIGN and (k.endswith("+") or v.startswith(('"', "'")) and (len(v) < 2 or v[-1] != v[0])
                                       or v.endswith("$") and line[m.end():m.end() + 1] == "("):   # L+=..., a value that goes on in the next line, L=$(...
                k, got = k.rstrip("+"), ["\0"]
            if m.re is LOOP:
                got = [w for x in got for w in loop_words(re.sub("[\"']", " ", x))]
            got = [re.sub(r"^~(?=/|$)", str(Path.home()), x.strip("\"'")) for x in got]
            env.setdefault(k, [])
            env[k] = env[k] + [g for g in got if g not in env[k]]
        filled = fill(line)
        lines += filled
        for f in [Path(f) for x in filled if not x.lstrip().startswith("#") for f in LOADS.findall(re.sub(r"(?<=[\s\"'])~/", str(Path.home()) + "/", x))]:
            try:
                if f in seen:
                    continue
                if "\0" in str(f) or len(seen) >= MOST_FILES or f.stat().st_size > MOST_BYTES:
                    UNREAD.add(str(f).replace("\0", "?"))
                    continue
                seen.add(f)
                todo += f.read_text(errors="replace").splitlines()[::-1]
            except (OSError, ValueError):
                continue   # not there: the job will fail on it, or makes it first
    out, was = re.sub(r"/+", "/", "\n".join(lines).replace("~/", str(Path.home()) + "/")), None
    while "/../" in out and out != was:   # /a/b/../c is /a/c
        out, was = re.sub(r"/(?!\.\./)[^/\s\0\"']+/\.\.(?=/)", "", out), out
    return out


def names(script: str, target: Path, sure: bool = False) -> str:
    """How an expanded script names this target, "" when it does not. "path": its path or its checkout's as a whole word.
    Unless `sure`, also "name": its folder's name alone, or "guess": a target path with a variable nobody could fill in
    that begins and ends as this one does."""
    low = re.sub(r"/+", "/", script).lower()   # the disk ignores case: ~/Repos is ~/repos
    owner = target.parent if target.name == "target" else target
    for p in {target, owner}:
        if re.search(re.escape(str(p).lower()) + r"(?![\w.-])", low):
            return "path"
    if sure:
        return ""
    word = owner.name if owner != artifacts() else target.name
    if re.search(r"(?<![\w.-])" + re.escape(word.lower()) + r"(?![\w.-])", low):
        return "name"
    path = str(target).lower()
    for m in re.finditer(r"(cargo_target_dir=|--target(?:-dir)?[ =])?[\"']?([^\s\"';]*\0[^\s\"';]*)", low):
        head, tail = m.group(2).split("\0", 1)[0], m.group(2).rsplit("\0", 1)[1].rstrip("/")
        if (m.group(1) or "target" in tail) and path.endswith(tail) and (not head.startswith("/") or path.startswith(head)):
            return "guess"
    return ""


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
    """A folder cargo built in, and nothing else: a checkout someone built into its own root is source, never a target.
    A full check's own folder counts by its name: one ended early has neither of cargo's files yet."""
    return (p.is_dir() and not p.is_symlink() and ((p / "CACHEDIR.TAG").exists() or (p / ".rustc_info.json").exists() or bool(FULL_CHECK.match(p.name)))
            and not (p / ".git").exists() and not (p / "Cargo.toml").exists() and not LEFT.search(p.name))


def targets(root: Path | None = None) -> list[Path]:
    """The cargo targets under artifacts/, never through a symlink and never inside another target."""
    out = []

    def walk(d: Path, depth: int) -> None:
        for p in sorted(d.iterdir()):
            if p.is_symlink() or not p.is_dir() or LEFT.search(p.name):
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
    return newest(marks)


def newest(marks: list[Path]) -> float:
    """The latest change of these, or now when none can be read: a folder that is going away under us is in use."""
    got = []
    for m in marks:
        try:
            got.append(m.stat().st_mtime)
        except OSError:
            continue
    return max(got) if got else time.time()


def last_used(target: Path) -> float:
    s = target / STAMP
    return max(last_built(target), newest([s]) if s.exists() else 0)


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


def delete(target: Path, why: str, roots: list[Path] | None = None) -> bool:
    """Delete one target under artifacts/ (or the sweep's `roots`): renamed first, so no job can start on a half-deleted one; the queue is read once
    more after the rename, and a job that named it meanwhile gets it back."""
    roots = [r.resolve() for r in roots or [artifacts()]]
    if not set(roots) & set(target.resolve().parents) or target.is_symlink() or not is_target(target):
        log("REFUSED %s: not a cargo target under %s" % (target, ", ".join(map(str, roots))))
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
    if aside.exists():
        raise OSError("%s could not be deleted whole: %d MB left at %s" % (target.name, size_mb(aside), aside))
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


# ---------------------------------------------------------------- the hourly budget (disk_sweep.sh calls it)

OLD_DAYS = 14
KEEP_BANKS = 5
RECORD_SUFFIXES = {".json", ".jsonl", ".txt", ".toml", ".md"}   # what an old gate run is remembered by: its small text files
RECORD_MAX = 2 << 20                                            # (test262's per-test lists are 10 MB each and go)
OUTSIDE_IDLE_H = 12    # checkouts people build in by hand (~/Repos/.worktrees, ~/c2x): disk_sweep.sh's own rule
SWEEP_LIMIT_S = 1800   # a sweep that hangs ends itself, so the next one gets the lock
STALE_H = 3
NEVER = {"hiwave-macos", "macseat"}


def store() -> Path:
    return Path(os.environ.get("HIWAVE_GATE_STORE") or Path.home() / "Library/Application Support/hiwave/gate-store")


def build_roots() -> list[Path]:
    """Where build folders live: artifacts/, and the checkouts disk_sweep.sh already looks after. Not ~/grok."""
    more = os.environ.get("CLEANUP_ROOTS")
    extra = [Path(p) for p in more.split(":") if p] if more is not None else [Path.home() / "Repos/.worktrees", Path.home() / "c2x"]
    return [artifacts(), *[p for p in extra if p.is_dir()]]


def kept_names() -> set[str]:
    """disk_sweep.keep, beside this file (installed) or in scripts/maint (a checkout)."""
    here = Path(__file__).resolve().parent
    for f in (here / "disk_sweep.keep", here.parent / "maint/disk_sweep.keep"):
        if f.exists():
            return {l.split("#")[0].strip() for l in f.read_text().splitlines()} - {""}
    raise RuntimeError("no keep list (disk_sweep.keep): nothing may be deleted without it")


def free_gb() -> int:
    return shutil.disk_usage(artifacts()).free >> 30


class SweepTooLong(BaseException):
    """The sweep's own time limit. Not an Exception: the code it interrupts ignores OSError in places, and must not ignore this."""


GUESSED: dict[str, list[str]] = {}   # job: the idle folders this sweep kept only because a path in it cannot be resolved
FAILED: list[str] = []   # what went wrong in this sweep; each is logged where it happens


def guarded(what: str, fn, *args) -> int:
    """fn(*args), where a failure is logged and counted and the sweep goes on with the next folder or step."""
    try:
        return fn(*args) or 0
    except Exception as e:  # noqa: BLE001
        FAILED.append(what)
        log("FAILED %s: %s: %s" % (what, type(e).__name__, str(e)[:200]))
        return 0


def held(t: Path, idle_min: float, keep: set[str]) -> str | None:
    """Why this target must stay, or None."""
    age = (time.time() - last_used(t)) / 60
    if set(t.parts) & keep:
        return "on the keep list"
    if age < idle_min:
        return "used %d min ago" % age
    named = {j: how for j, s in scripts().items() if (how := names(s, t))}
    sure = next((j + " names it" for j, how in named.items() if how != "guess"), None)
    other = sure or keep_reason(t) or in_use(t)
    if other or not named:
        return other
    for j in named:
        GUESSED.setdefault(j, []).append(str(t.relative_to(artifacts()) if artifacts() in t.parents else t))
    return "%s may mean it: a path there cannot be resolved" % ", ".join(named)


def take(t: Path, idle_min: float, keep: set[str], dry: bool, why: str = "") -> int:
    """Delete one target unless something holds it; the MB freed."""
    hold = held(t, idle_min, keep)
    if hold:
        print("keep %s (%s)" % (t, hold))
        return 0
    mb, why = size_mb(t), "idle %d min, no job names it%s" % ((time.time() - last_used(t)) / 60, why)
    if dry:
        print("would delete %d MB %s (%s)" % (mb, t, why))
        return mb
    try:
        return mb if delete(t, why, roots=build_roots()) else 0
    except FileNotFoundError:
        if t.exists():
            raise
        print("gone %s (its own job removed it)" % t)
        return 0


def sweep_targets(most_gb: int, want_free_gb: int, dry: bool) -> int:
    """Idle targets under artifacts/ go after DISK_TARGET_IDLE_MIN, always; an old head's at once. In the other checkouts, where people build by
    hand, idle ones go after OUTSIDE_IDLE_H, least recently used first, and only while build folders hold more than
    `most_gb` together or less than `want_free_gb` is free. Returns the MB freed."""
    keep, freed = KEEP | NEVER | kept_names(), 0
    for t in targets():
        old = (t / OLD_HEAD).exists()
        freed += guarded("target %s" % t, take, t, 0 if old else limits.get("DISK_TARGET_IDLE_MIN"), keep, dry, "; its head was replaced" if old else "")
    sizes = {t: size_mb(t) for r in build_roots() for t in targets(r)}   # du counts blocks shared by APFS clones each time
    total = sum(sizes.values()) - (freed if dry else 0)
    over = lambda: total > most_gb * 1024 or free_gb() + (freed // 1024 if dry else 0) < want_free_gb  # noqa: E731
    outside = [t for t in sizes if artifacts() not in t.parents]
    for t in sorted(outside, key=last_used):
        if not over():
            break
        mb = guarded("target %s" % t, take, t, OUTSIDE_IDLE_H * 60, keep, dry, "; budget")
        total, freed = total - mb, freed + mb
    if over():
        (print if dry else log)("OVER BUDGET: build folders hold up to %d of %d GB, %d GB free of the %d wanted; what is left is in use" % (
            total // 1024, most_gb, free_gb(), want_free_gb))
    return freed


def mark_old_heads(heads: dict[int, str]) -> None:
    """`heads`: {PR: head sha} of every open PR. A full check's build folder for any other head goes in the next sweep,
    unless a job still names it or a process uses it."""
    for t in sorted(artifacts().glob("smk-pr*-target")):
        m = FULL_CHECK.match(t.name)
        if m and is_target(t) and heads.get(int(m.group(1)), "")[:8] != m.group(2) and not (t / OLD_HEAD).exists():
            (t / OLD_HEAD).write_text("")


def sweep_early(now: float | None = None) -> bool:
    """Start the hourly sweep now when less than DISK_SWEEP_EARLY_GB is free (the poller asks every five minutes): 50 GB can
    go in an hour. Not within EARLY_GAP_MIN of the last sweep's end; launchd ignores it while one runs."""
    if free_gb() >= limits.get("DISK_SWEEP_EARLY_GB"):
        return False
    try:
        ends = re.findall(r"^\[(\S+ \S+)\] SWEEP ", (state_dir() / "cleanup.log").read_text(errors="replace"), re.M)
    except OSError:
        ends = []
    if ends and (now or time.time()) - time.mktime(time.strptime(ends[-1], "%Y-%m-%d %H:%M:%S")) < EARLY_GAP_MIN * 60:
        return False
    return subprocess.run(["launchctl", "kickstart", "gui/%d/%s" % (os.getuid(), SWEEP_JOB)], capture_output=True).returncode == 0


def sweep_leftovers(dry: bool) -> int:
    """Folders a deletion renamed and could not finish, once the process that did it is gone."""
    freed = 0
    for r in [r.resolve() for r in build_roots()]:
        for p in [q for n in range(1, DEPTH + 1) for q in r.glob("/".join(["*"] * n)) if LEFT.search(q.name) and q.is_dir() and not q.is_symlink()
                  and q.resolve() == q]:   # reached through no link: inside this root
            try:
                os.kill(int(LEFT.search(p.name).group(1)), 0)
                continue
            except ProcessLookupError:
                pass
            except PermissionError:
                continue
            freed += guarded("leftover %s" % p, drop, p, "a deletion that had not finished", dry)
    return freed


def drop(p: Path, what: str, dry: bool) -> int:
    mb = size_mb(p)
    if dry:
        print("would delete %d MB %s (%s)" % (mb, p, what))
    else:
        shutil.rmtree(p) if p.is_dir() and not p.is_symlink() else p.unlink()
        log("DELETED %d MB %s (%s)" % (mb, p, what))
    return mb


def sweep_store(dry: bool, now: float | None = None) -> int:
    """Gate runs older than OLD_DAYS keep only their small text files (RECORD_SUFFIXES). Saved baselines that old go unless they are the tip gate's
    base, among the newest KEEP_BANKS, named by a job, or the `previous` of a batch config written since."""
    root, now, freed = store(), now or time.time(), 0
    if not root.is_dir():
        return 0
    old = lambda p: now - p.stat().st_mtime > OLD_DAYS * 86400  # noqa: E731
    jobs = "\n".join(scripts().values())
    named = {int(n) for n in re.findall(r"batch(\d+)", jobs)}
    try:
        named.add(int(json.loads((root / "tip.json").read_text())["good"]))
    except (OSError, ValueError, KeyError):
        raise RuntimeError("tip.json is not readable, so the tip gate's base is not known: nothing swept in the gate store")
    for c in (root / "batches").glob("*.toml"):
        if not old(c):
            named |= {int(n) for n in re.findall(r"^(?:previous|number)\s*=\s*(\d+)", c.read_text(errors="replace"), re.M)}
    num = lambda p: int(re.match(r"batch(\d+)", p.name).group(1))  # noqa: E731

    for run in sorted(p for p in (root / "runs").glob("batch*") if re.match(r"batch\d+", p.name) and p.is_dir() and not p.is_symlink()):
        if num(run) in named or not old(run):
            continue
        for p in sorted(run.iterdir()):
            if not (p.is_file() and p.suffix in RECORD_SUFFIXES and p.stat().st_size <= RECORD_MAX):
                freed += guarded("gate run %s" % p, drop, p, "gate run older than %d days" % OLD_DAYS, dry)
    banks = sorted((p for p in (root / "bank").glob("batch*") if re.fullmatch(r"batch\d+", p.name) and p.is_dir()), key=lambda p: p.stat().st_mtime)
    for b in banks[:-KEEP_BANKS]:
        if num(b) not in named and old(b):
            freed += guarded("baseline %s" % b, drop, b, "saved baseline nothing refers to", dry)
    return freed


def sweep_logs(dry: bool, now: float | None = None) -> int:
    now, n, b = now or time.time(), 0, 0
    for f in (queue() / "done").iterdir():
        if f.is_file() and not f.is_symlink() and f.suffix in (".log", ".cmd") and now - f.stat().st_mtime > OLD_DAYS * 86400:
            n, b = n + 1, b + f.stat().st_blocks * 512
            if not dry:
                f.unlink()
    if n:
        (print if dry else log)("%s %d MB in %d job logs older than %d days" % ("would delete" if dry else "DELETED", b >> 20, n, OLD_DAYS))
    return b >> 20


def daily_line(now: float | None = None) -> str:
    """The cleanup's one line for the daily report: what went in the last 24 h, and first of all whether it still works."""
    now = now or time.time()
    n = mb = 0
    over = seen = bad = ""
    ok = 0.0
    try:
        lines = (state_dir() / "cleanup.log").read_text(errors="replace").splitlines()
    except OSError:
        lines = []
    for line in lines:
        m = re.match(r"\[(\S+ \S+)\] (.*)", line)
        if not m:
            continue
        at, msg = time.mktime(time.strptime(m.group(1), "%Y-%m-%d %H:%M:%S")), m.group(2)
        if msg.startswith("SWEEP OK"):
            ok, bad, over, seen = at, "", seen, ""
        elif msg.startswith("SWEEP WARNING"):   # it ran, and the reader must see what it could not do
            ok, bad, over, seen = at, msg, seen, ""
        elif msg.startswith("SWEEP FAILED"):
            bad, over, seen = msg, seen, ""
        elif msg.startswith("OVER BUDGET"):
            seen = msg   # said before its sweep's last line: it counts for that sweep
        d = re.match(r"DELETED (\d+) MB|.*: trimmed (\d+) MB", msg)
        if d and at >= now - 86400:
            n, mb = n + 1, mb + int(d.group(1) or d.group(2))
    age = (now - ok) / 3600
    state = "**CLEANUP NOT WORKING: no sweep has ever finished.** " if not ok else \
        "**CLEANUP NOT WORKING: the last good sweep was %d h ago.** " % age if age > STALE_H else ""
    return "Disk: %s%d GB cleaned up in %d steps in the last day, %d GB free.%s%s" % (
        state, mb // 1024, n, free_gb(), " Last sweep: " + bad + "." if bad else "", " " + over if over else "")


def sweep(dry: bool = False) -> int:
    """Every step, each on its own: one that fails is logged and the rest still run. Exit code 1 when anything failed.
    It ends as a WARNING, not OK, when it kept folders only for a path it cannot resolve, or freed nothing with little
    space left: from 2026-12-21 to 24 it said OK every hour while two such jobs held every folder."""
    def too_long(*_):
        raise SweepTooLong("the sweep took over %d min" % (SWEEP_LIMIT_S // 60))
    FAILED.clear()
    GUESSED.clear()
    UNREAD.clear()
    signal.signal(signal.SIGALRM, too_long)
    signal.alarm(SWEEP_LIMIT_S)
    freed = 0
    try:
        with open(state_dir() / "cleanup.lock", "w") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            for what, fn, args in (("build folders", sweep_targets, (limits.get("DISK_TARGETS_MAX_GB"), limits.get("DISK_SWEEP_FREE_GB"), dry)),
                                   ("leftovers", sweep_leftovers, (dry,)), ("gate store", sweep_store, (dry,)), ("job logs", sweep_logs, (dry,))):
                freed += guarded(what, fn, *args)
    except SweepTooLong as e:
        FAILED.append("time limit")
        log("FAILED sweep: %s" % e)
    finally:
        signal.alarm(0)
    end = "SWEEP FAILED in %d places (%s)" % (len(FAILED), ", ".join(FAILED)[:200]) if FAILED else "SWEEP OK"
    doubts = ["%s holds %d folders by a path that cannot be resolved: %s" % (j, len(ts), ", ".join(ts[:3]) + (", .." if len(ts) > 3 else "")) for j, ts in GUESSED.items()]
    if UNREAD:
        doubts.append("scripts that jobs load were not read: %s" % ", ".join(sorted(UNREAD)[:3]))
    if not freed and free_gb() < limits.get("DISK_SWEEP_EARLY_GB"):
        doubts.append("under %d GB free and nothing to delete" % limits.get("DISK_SWEEP_EARLY_GB"))
    if doubts and not FAILED:
        end = "SWEEP WARNING (%s)" % "; ".join(doubts)[:600]
    (print if dry else log)("%s%s: %d MB, %d GB free now" % (end, " (dry run)" if dry else "", freed, free_gb()))
    return 1 if FAILED else 0


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    j = sub.add_parser("job")
    j.add_argument("name")
    j.add_argument("start", type=float)
    sub.add_parser("sweep").add_argument("--dry-run", action="store_true")
    sub.add_parser("daily")
    a = ap.parse_args(argv)
    if a.cmd == "daily":
        print(daily_line())
        return 0
    if a.cmd == "sweep":
        return sweep(a.dry_run)
    return after_job(a.name, a.start)


if __name__ == "__main__":
    sys.exit(main())
