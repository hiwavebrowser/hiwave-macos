#!/usr/bin/env python3
"""DISK-LEFTOVERS: an inventory of build and work leftovers on disk. Read-only: it never deletes anything.

    python3 tools/disk/leftovers.py ROOT [ROOT ...] [--children ROOT ...] [--json OUT] [--days 14]

Python 3.9+, standard library only; macOS, Linux and Windows.

What it lists, under each ROOT (walked to --depth, default 4):
  repo     every git clone or worktree (a folder holding .git): its branch, whether HEAD is in the
           remote's develop (origin/develop, else origin/main or origin/master), the branch's PR state
           (gh, when it is installed and logged in; --pr-states FILE on a machine without it; --no-gh to
           skip), dirty or not, last change, size.
  target   every cargo target folder (target*, _target*, holding CACHEDIR.TAG or .rustc_info.json):
           size and the age of its newest entry.
  ignored  every folder git ignores inside a repo that is at least --min-gb (node_modules, caches,
           captures, ...), other than the targets.
  other    with --children ROOT: every direct child of ROOT that is none of the above (old clones
           without .git, scratch, runs, artifacts), with its size and age.

Each item gets a verdict:
  KEEP   develop / master / main; a branch with an open PR; anything a running process has as its
         working folder, holds a file open in, or names on its command line; a name on the keep-list (scripts/maint/
         disk_sweep.keep, plus --keep); a seed or shared build target; gate-state runs newer than
         --retention-days (7, DISK-SWEEP's rule); the Ladybird build and the benchmark folder.
  SAFE   nothing running from it, unchanged for --safe-days (3), and: a linked worktree (never a main
         checkout) whose HEAD is in develop or whose PR was merged or closed, with no untracked or
         modified file (git-ignored files do not count), no commit that is on no remote, and no stash;
         any idle cargo target (it is build output); an ignored folder or scratch older than --days
         inside / beside such work.
  CHECK  everything else (unmerged work, no PR, a main checkout, untracked or modified files, local-only
         commits, stashes, recent, or not measurable).

Sizes use `du -sk` where it exists (a per-item --du-timeout, default 600 s) and a Python walk
elsewhere; an item whose size could not be read in time has size null and says so.
Output: a summary table on stdout; with --json, every item as JSON.
"""
from __future__ import annotations

import argparse
import fnmatch
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
KEEP_FILE = HERE.parent.parent / "scripts" / "maint" / "disk_sweep.keep"
PROTECTED_BRANCHES = ("develop", "master", "main")
DEFAULT_KEEP = ("_seed", "*seed*", "*zg-measure*", "*ladybird*", "*Ladybird*", "*shared*")
TARGET_MARKERS = ("CACHEDIR.TAG", ".rustc_info.json")
SCRATCH = re.compile(r"(scratch|tmp|temp|artifacts?|runs?\d*|bisect\d*|try\d+|old|bak|backup|archive|copy)", re.I)
HOME_STANDARD = {"Library", "Applications", "Desktop", "Documents", "Downloads", "Movies", "Music", "Pictures",
                 "Public", "AppData", "OneDrive", "Favorites", "Contacts", "Links", "Saved Games", "Searches",
                 "Videos", "snap"}
GATE_STATE = re.compile(r"(gate-state|gate-store|gate-queue)", re.I)
SKIP_WALK = {".git", "node_modules", "__pycache__"}
GB = 1024 ** 3
DAY = 86400.0


# ------------------------------------------------------------------ small helpers

def run(argv, cwd=None, timeout=60):
    """(rc, stdout) of a command; rc None when it could not run or timed out."""
    try:
        p = subprocess.run(argv, cwd=cwd, capture_output=True, text=True, timeout=timeout,
                           errors="replace")
        return p.returncode, p.stdout
    except (OSError, subprocess.SubprocessError):
        return None, ""


def git(path, *args, timeout=60):
    # --no-optional-locks: `status` must not rewrite the index (a read-only scan, and the index mtime is not touched)
    rc, out = run(["git", "--no-optional-locks", "-C", str(path), *[x for x in args if x != "--no-optional-locks"]],
                  timeout=timeout)
    return (out.strip() if rc == 0 else None)


def mtime(p: Path) -> float:
    try:
        return p.lstat().st_mtime
    except OSError:
        return 0.0


def newest(p: Path, depth: int = 2, cap: int = 20000, skip_git: bool = False) -> float:
    """Newest mtime of p and its entries to `depth` (folders' mtimes move when their entries do)."""
    best, seen, stack = mtime(p), 0, [(p, 0)]
    while stack and seen < cap:
        d, lvl = stack.pop()
        try:
            with os.scandir(d) as it:
                for e in it:
                    seen += 1
                    if skip_git and e.name == ".git":
                        continue
                    try:
                        st = e.stat(follow_symlinks=False)
                    except OSError:
                        continue
                    best = max(best, st.st_mtime)
                    if lvl + 1 < depth and e.is_dir(follow_symlinks=False) and e.name != ".git":
                        stack.append((Path(e.path), lvl + 1))
        except OSError:
            continue
    return best


def size_bytes(p: Path, timeout: float):
    """(bytes or None, note)."""
    if shutil.which("du") and os.name != "nt":
        rc, out = run(["du", "-sk", str(p)], timeout=timeout)
        if rc is not None and out.strip():  # du exits 1 on an unreadable entry but still prints the total
            try:
                return int(out.split()[0]) * 1024, ("" if rc == 0 else "du: some entries unreadable")
            except ValueError:
                pass
        if rc is None:
            return None, "size: du timed out after %ds" % timeout
    total, t0, stack = 0, time.time(), [str(p)]
    while stack:
        if time.time() - t0 > timeout:
            return None, "size: walk timed out after %ds" % timeout
        d = stack.pop()
        try:
            with os.scandir(d) as it:
                for e in it:
                    try:
                        if e.is_dir(follow_symlinks=False):
                            stack.append(e.path)
                        else:
                            total += e.stat(follow_symlinks=False).st_size
                    except OSError:
                        pass
        except OSError:
            pass
    return total, ""


def inside(child: str, parent: str) -> bool:
    c, p = os.path.normcase(child), os.path.normcase(parent).rstrip("\\/")
    return c == p or c.startswith(p + os.sep)


# ------------------------------------------------------------------ what is running

def running_paths():
    """(held, cmdlines) of live processes this user can see. `held`: every working folder and every file held open
    (macOS `lsof -Fn`, Linux /proc/<pid>/fd); an item containing one is KEEP. Each a list of strings."""
    cwds, cmds = [], []
    if sys.platform.startswith("linux"):
        for pid in os.listdir("/proc"):
            if not pid.isdigit():
                continue
            try:
                cwds.append(os.readlink("/proc/%s/cwd" % pid))
            except OSError:
                pass
            try:
                fds = os.listdir("/proc/%s/fd" % pid)
            except OSError:
                fds = []
            for fd in fds:
                try:
                    t = os.readlink("/proc/%s/fd/%s" % (pid, fd))
                except OSError:
                    continue
                if t.startswith("/"):
                    cwds.append(t)
            for f in ("cmdline", "environ"):
                try:
                    cmds.append(Path("/proc/%s/%s" % (pid, f)).read_bytes().replace(b"\0", b" ").decode("utf-8", "replace"))
                except OSError:
                    pass
    elif os.name == "nt":
        rc, out = run(["powershell", "-NoProfile", "-Command",
                       "Get-CimInstance Win32_Process | ForEach-Object { $_.ExecutablePath; $_.CommandLine }"],
                      timeout=120)
        cmds = [l for l in out.splitlines() if l.strip()]
    else:  # macOS / BSD
        # every open file and working folder of this user's processes (cwd, txt, numbered fds); sockets and pipes
        # have no absolute path and are dropped
        rc, out = run(["lsof", "-n", "-P", "-w", "-Fn", "-u", str(os.getuid())], timeout=300)
        cwds = sorted({l[1:] for l in out.splitlines() if l.startswith("n/")})
        rc, out = run(["ps", "-axwwE", "-o", "command="], timeout=60)
        cmds = out.splitlines()
    return cwds, cmds


def busy(path: str, cwds, cmds) -> bool:
    if any(inside(c, path) for c in cwds):
        return True
    needle = path.rstrip("\\/")
    for c in cmds:
        i = c.find(needle)
        while i >= 0:
            after = c[i + len(needle):i + len(needle) + 1]
            if after in ("", " ", "/", "\\", ":", "\"", "'", "=", ";"):
                return True
            i = c.find(needle, i + 1)
    return False


# ------------------------------------------------------------------ git facts

class PRs:
    """branch -> PR state per GitHub repo slug, through `gh` (cached; empty when gh is not usable)."""

    def __init__(self, enabled: bool, states_file: str | None = None):
        self.enabled = enabled and shutil.which("gh") is not None
        self.cache = {}
        self.fixed = None
        if states_file:  # a machine without gh: `gh pr list --state all --json headRefName,state,number` saved elsewhere
            self.fixed = {}
            for pr in json.loads(Path(states_file).read_text()):
                self.fixed.setdefault(pr["headRefName"], (pr["state"], pr["number"]))

    def state(self, slug, branch):
        if self.fixed is not None and branch:
            return self.fixed.get(branch)
        if not (self.enabled and slug and branch):
            return None
        if slug not in self.cache:
            rc, out = run(["gh", "pr", "list", "--repo", slug, "--state", "all", "--limit", "3000",
                           "--json", "headRefName,state,number"], timeout=180)
            m = {}
            if rc == 0:
                try:
                    for pr in json.loads(out):  # newest first: keep the newest PR per branch
                        m.setdefault(pr["headRefName"], (pr["state"], pr["number"]))
                except ValueError:
                    pass
            self.cache[slug] = m
        return self.cache[slug].get(branch)


def slug_of(url):
    m = re.search(r"github\.com[:/]([^/]+/[^/]+?)(\.git)?/?$", url or "")
    return m.group(1) if m else None


def repo_facts(path: Path, prs: PRs) -> dict:
    f = {"branch": git(path, "rev-parse", "--abbrev-ref", "HEAD")}
    base = None
    for ref in ("origin/develop", "origin/main", "origin/master"):
        if git(path, "rev-parse", "--verify", "-q", ref) is not None:
            base = ref
            break
    f["base_ref"] = base
    f["base_ref_date"] = git(path, "log", "-1", "--format=%cs", base) if base else None
    rc, _ = run(["git", "-C", str(path), "merge-base", "--is-ancestor", "HEAD", base]) if base else (None, "")
    f["head_in_base"] = (rc == 0) if rc in (0, 1) else None
    # untracked files count (ignored ones do not: target/ and the like are cargo output, sized separately)
    st = git(path, "--no-optional-locks", "status", "--porcelain", "--untracked-files=normal", timeout=300)
    lines = [] if st is None else st.splitlines()
    f["untracked"] = None if st is None else sum(1 for l in lines if l.startswith("??"))
    f["modified"] = None if st is None else sum(1 for l in lines if not l.startswith("??"))
    f["dirty"] = None if st is None else bool(lines)
    # commits on HEAD that no remote-tracking ref has (whether or not the branch has an upstream)
    up = git(path, "rev-list", "--count", "HEAD", "--not", "--remotes")
    f["unpushed"] = int(up) if up and up.isdigit() else None
    stash = git(path, "stash", "list")
    f["stashes"] = None if stash is None else len(stash.splitlines())
    gd, cd = git(path, "rev-parse", "--absolute-git-dir"), git(path, "rev-parse", "--git-common-dir")
    if gd and cd and not os.path.isabs(cd):
        cd = os.path.normpath(os.path.join(str(path), cd))
    # a linked worktree has its own git dir under the common one; a main checkout's git dir is the common one
    f["worktree"] = None if not (gd and cd) else os.path.realpath(gd) != os.path.realpath(cd)
    pr = prs.state(slug_of(git(path, "remote", "get-url", "origin")), f["branch"])
    f["pr_state"], f["pr"] = (pr if pr else (None, None))
    gd = git(path, "rev-parse", "--absolute-git-dir")
    # last change: the working tree's top entries (not .git) and the last move of HEAD (its reflog)
    f["last_change"] = max(newest(path, 1, skip_git=True), mtime(Path(gd) / "logs" / "HEAD") if gd else 0)
    return f


def ignored_dirs(path: Path, timeout=300):
    """Top-level folders git ignores in this checkout (relative names)."""
    rc, out = run(["git", "-C", str(path), "ls-files", "--others", "--ignored", "--exclude-standard",
                   "--directory", "--no-empty-directory"], timeout=timeout)
    return [l.rstrip("/") for l in out.splitlines() if l.endswith("/")] if rc == 0 else []


def is_target(p: Path) -> bool:
    n = p.name
    return (n.startswith("target") or n.startswith("_target")) and any((p / m).exists() for m in TARGET_MARKERS)


# ------------------------------------------------------------------ verdicts

class Rules:
    def __init__(self, a, cwds, cmds):
        self.a, self.cwds, self.cmds, self.now = a, cwds, cmds, time.time()
        self.keep = list(DEFAULT_KEEP) + list(a.keep or [])
        if KEEP_FILE.exists():
            self.keep += [l.split("#")[0].strip() for l in KEEP_FILE.read_text().splitlines() if l.split("#")[0].strip()]

    def kept_name(self, p: Path) -> str | None:
        for part in p.parts[-3:]:
            for pat in self.keep:
                if fnmatch.fnmatch(part, pat):
                    return pat
        return None

    def age_days(self, t):
        return (self.now - t) / DAY if t else None

    def common(self, item, p: Path):
        """A KEEP reason shared by every kind, or None."""
        if busy(str(p), self.cwds, self.cmds):
            return "a running process uses it"
        k = self.kept_name(p)
        if k:
            return "keep-list (%s)" % k
        if GATE_STATE.search(str(p)) and (item["age_days"] or 0) < self.a.retention_days:
            return "gate state within %d-day retention" % self.a.retention_days
        return None

    def repo(self, item, p: Path):
        f = item["git"]
        why = self.common(item, p)
        if why:
            return "KEEP", why
        if f["branch"] in PROTECTED_BRANCHES:
            return "KEEP", "on %s" % f["branch"]
        if f["pr_state"] == "OPEN":
            return "KEEP", "open PR #%s" % f["pr"]
        done = f["head_in_base"] or f["pr_state"] in ("MERGED", "CLOSED")
        if not done:
            return "CHECK", ("HEAD not in %s, no merged/closed PR" % f["base_ref"]) if f["base_ref"] else "no develop/main ref"
        if f.get("worktree") is not True:
            return "CHECK", "main repo checkout, not a worktree" if f.get("worktree") is False else "worktree status unknown"
        if f["dirty"] is not False:
            if f["dirty"] is None:
                return "CHECK", "status unreadable"
            return "CHECK", "%d untracked, %d modified files" % (f.get("untracked") or 0, f.get("modified") or 0)
        if f.get("unpushed") != 0:
            return "CHECK", ("%d commits on no remote" % f["unpushed"]) if f.get("unpushed") else "unpushed count unreadable"
        if f.get("stashes") != 0:
            return "CHECK", ("%d stashes" % f["stashes"]) if f.get("stashes") else "stash list unreadable"
        if (item["age_days"] or 0) < self.a.safe_days:
            return "CHECK", "changed in the last %d days" % self.a.safe_days
        return "SAFE", ("HEAD in %s" % f["base_ref"]) if f["head_in_base"] else "PR #%s %s" % (f["pr"], f["pr_state"].lower())

    def target(self, item, p: Path):
        why = self.common(item, p.parent) or self.common(item, p)
        if why:
            return "KEEP", why
        if (item["age_days"] or 0) < self.a.safe_days:
            return "CHECK", "built in the last %d days" % self.a.safe_days
        return "SAFE", "cargo output, idle %d days" % item["age_days"]

    def loose(self, item, p: Path, parent_verdict=None):
        why = self.common(item, p)
        if why:
            return "KEEP", why
        age = item["age_days"] or 0
        if p.name in HOME_STANDARD:
            return "KEEP", "standard folder"
        if age < self.a.safe_days:
            return "CHECK", "changed in the last %d days" % self.a.safe_days
        if GATE_STATE.search(str(p)):  # common() kept it when it was newer than the retention
            return "SAFE", "gate state idle %d days, past the %d-day retention" % (age, self.a.retention_days)
        if parent_verdict == "SAFE" or (age >= self.a.days and SCRATCH.search(p.name)):
            return "SAFE", "idle %d days%s" % (age, ", in finished work" if parent_verdict == "SAFE" else ", scratch-like name")
        return "CHECK", "idle %d days; not known to be scratch" % age


# ------------------------------------------------------------------ the scan

def scan(a) -> list[dict]:
    cwds, cmds = running_paths()
    rules = Rules(a, cwds, cmds)
    prs = PRs(not a.no_gh, a.pr_states)
    items, covered = [], []

    def add(kind, p: Path, extra=None, parent=None, sized=None):
        it = {"kind": kind, "path": str(p), "parent": parent}
        it.update(extra or {})
        sz, note = sized if sized is not None else size_bytes(p, a.du_timeout)
        it["bytes"], it["notes"] = sz, [note] if note else []
        it["last_change"] = it.get("last_change") or newest(p, 2)
        it["age_days"] = round(rules.age_days(it["last_change"]), 1) if it["last_change"] else None
        items.append(it)
        covered.append(str(p))
        return it

    def walk(d: Path, lvl: int):
        try:
            entries = sorted(os.scandir(d), key=lambda e: e.name)
        except OSError:
            return
        for e in entries:
            if not e.is_dir(follow_symlinks=False) or e.name in SKIP_WALK:
                continue
            p = Path(e.path)
            if (p / ".git").exists():
                do_repo(p)
            elif is_target(p):
                t = add("target", p)
                t["verdict"], t["why"] = rules.target(t, p)
            elif lvl + 1 < a.depth:
                walk(p, lvl + 1)

    def do_repo(p: Path):
        f = repo_facts(p, prs)
        r = add("repo", p, {"git": f, "last_change": f["last_change"]})
        r["verdict"], r["why"] = rules.repo(r, p)
        nested = 0
        for name in ignored_dirs(p):
            q = p / name
            if q.is_symlink() or not q.is_dir():
                continue
            if is_target(q):
                t = add("target", q, parent=str(p))
                t["verdict"], t["why"] = rules.target(t, q)
            else:
                sized = size_bytes(q, a.du_timeout)
                if sized[0] is None or sized[0] < a.min_gb * GB:
                    continue
                t = add("ignored", q, parent=str(p), sized=sized)
                t["verdict"], t["why"] = rules.loose(t, q, r["verdict"])
            nested += t["bytes"] or 0
        r["bytes_own"] = (r["bytes"] - nested) if r["bytes"] is not None else None
        walk_children = [c for c in os.scandir(p) if c.is_dir(follow_symlinks=False) and c.name not in SKIP_WALK] \
            if p.is_dir() else []
        for c in walk_children:  # nested checkouts (e.g. .worktrees inside a clone)
            cp = Path(c.path)
            if cp.name.startswith(".worktrees") or cp.name in ("worktrees", "wt"):
                walk(cp, 1)

    for root in a.roots:
        rp = Path(root).expanduser().resolve()
        if not rp.is_dir():
            print("leftovers: not a folder, skipped: %s" % rp, file=sys.stderr)
            continue
        if (rp / ".git").exists():
            do_repo(rp)
        else:
            walk(rp, 0)
    for root in a.children or []:
        rp = Path(root).expanduser().resolve()
        try:
            kids = sorted(os.scandir(rp), key=lambda e: e.name)
        except OSError:
            continue
        for e in kids:
            p = Path(e.path)
            if not e.is_dir(follow_symlinks=False) or e.name.startswith(".") or e.name in HOME_STANDARD or any(inside(c, str(p)) or inside(str(p), c) for c in covered):
                continue
            it = add("other", p)
            it["verdict"], it["why"] = rules.loose(it, p)
    return items


# ------------------------------------------------------------------ report

def reclaimable(items):
    """GB by verdict, counting each byte once: a SAFE repo counts whole; otherwise its own part and its nested items."""
    by_path = {i["path"]: i for i in items}
    tot = {"SAFE": 0, "CHECK": 0, "KEEP": 0}
    for i in items:
        par = by_path.get(i.get("parent") or "")
        if par is not None and par["verdict"] == "SAFE":
            continue  # counted in its repo
        b = i["bytes_own"] if (i["kind"] == "repo" and i["verdict"] != "SAFE" and i.get("bytes_own") is not None) else i["bytes"]
        tot[i["verdict"]] += b or 0
    return {k: round(v / GB, 1) for k, v in tot.items()}


def table(items, top=10) -> str:
    out = []
    tot = reclaimable(items)
    out.append("Totals (GB, each byte counted once): SAFE %.1f  CHECK %.1f  KEEP %.1f" % (tot["SAFE"], tot["CHECK"], tot["KEEP"]))
    kinds = {}
    for i in items:
        k = kinds.setdefault((i["kind"], i["verdict"]), [0, 0])
        k[0] += 1
        k[1] += i["bytes"] or 0
    out.append("")
    out.append("%-8s %-6s %6s %9s" % ("kind", "verdict", "items", "GB"))
    for (kind, v), (n, b) in sorted(kinds.items()):
        out.append("%-8s %-6s %6d %9.1f" % (kind, v, n, b / GB))
    for v in ("SAFE", "CHECK"):
        rows = sorted((i for i in items if i["verdict"] == v), key=lambda i: -(i["bytes"] or 0))[:top]
        out.append("")
        out.append("Biggest %s:" % v)
        for i in rows:
            g = i.get("git") or {}
            out.append("  %7.1f GB  %-7s %5s d  %s  [%s]%s" % ((i["bytes"] or 0) / GB, i["kind"],
                       "-" if i["age_days"] is None else "%.0f" % i["age_days"], i["path"], i["why"],
                       ("  branch " + g["branch"]) if g.get("branch") else ""))
    return "\n".join(out)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("roots", nargs="*", help="folders to walk for checkouts and targets")
    ap.add_argument("--children", nargs="*", help="folders whose every direct child is listed (scratch, old clones)")
    ap.add_argument("--depth", type=int, default=4)
    ap.add_argument("--days", type=int, default=14, help="scratch older than this is SAFE (default 14)")
    ap.add_argument("--safe-days", type=int, default=3)
    ap.add_argument("--retention-days", type=int, default=7)
    ap.add_argument("--min-gb", type=float, default=1.0, help="smallest ignored folder listed (default 1 GB)")
    ap.add_argument("--du-timeout", type=int, default=600)
    ap.add_argument("--keep", action="append", help="extra keep-list name or glob (repeatable)")
    ap.add_argument("--no-gh", action="store_true", help="do not ask GitHub for PR states")
    ap.add_argument("--pr-states", help="JSON list from `gh pr list --state all --json headRefName,state,number` "
                    "(newest first), for a machine without gh")
    ap.add_argument("--json", help="write every item here")
    ap.add_argument("--top", type=int, default=10)
    a = ap.parse_args(argv)
    if not a.roots and not a.children:
        ap.error("give at least one ROOT or --children ROOT")
    items = scan(a)
    if a.json:
        Path(a.json).write_text(json.dumps({"generated": time.strftime("%Y-%m-%dT%H:%M:%S"), "platform": sys.platform,
                                            "totals_gb": reclaimable(items), "items": items}, indent=1))
    print(table(items, a.top))
    return 0


if __name__ == "__main__":
    sys.exit(main())
