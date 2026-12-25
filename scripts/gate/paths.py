#!/usr/bin/env python3
"""paths.toml: which checks a change can affect, from the paths it changes (docs/GATES.md, Path-to-stage map).

    paths.py plan <base> <head> [--repo DIR] [--metadata FILE]   the plan as JSON
    paths.py plan --files a b c [--metadata FILE]                the same for a list of paths

--metadata: `cargo metadata --format-version 1 --no-deps` output; without it the suites name crates only.
"""
from __future__ import annotations

import argparse
import ast
import fnmatch
import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path

HERE = Path(__file__).resolve().parent
MAP = HERE / "paths.toml"
ALL = ("suites", "startup", "realwindow", "board", "campaign", "wpt", "test262", "js_suites", "rs_pair_replay")
KNOWN = ("ci",) + ALL
SMOKE = ("suites", "startup", "realwindow")   # what the pre-merge smoke runs; the rest is the tip gate's
UNMAPPED = "(no rule: every stage, whole workspace)"


class MapError(ValueError):
    pass


def stages_constants(path: Path = HERE / "stages.py") -> dict:
    """RW_FULL_PATHS / RW_FULL_NAMES as stages.py defines them, read without importing it."""
    out = {}
    for node in ast.parse(path.read_text()).body:
        if isinstance(node, ast.Assign) and len(node.targets) == 1 and isinstance(node.targets[0], ast.Name):
            if node.targets[0].id in ("RW_FULL_PATHS", "RW_FULL_NAMES"):
                out[node.targets[0].id] = tuple(ast.literal_eval(node.value))
    return out


def load(path: Path = MAP) -> dict:
    d = tomllib.loads(Path(path).read_text())
    consts = None
    for i, r in enumerate(d.get("rule", [])):
        if r.get("match_from"):
            consts = consts or stages_constants()
            missing = [n for n in r["match_from"] if n not in consts]
            if missing:
                raise MapError("rule[%d] %s: stages.py has no %s" % (i, r.get("name", ""), missing))
            r["_prefixes"] = consts.get("RW_FULL_PATHS", ())
            r["_names"] = consts.get("RW_FULL_NAMES", ())
        if not (r.get("match") or r.get("match_from")) or not r.get("stages"):
            raise MapError("rule[%d] %s: needs match (or match_from) and stages" % (i, r.get("name", "")))
        bad = [s for s in r["stages"] if s not in KNOWN]
        if bad:
            raise MapError("rule[%d] %s: unknown stage(s) %s" % (i, r.get("name", ""), bad))
    return d


def matches(pattern: str, path: str) -> bool:
    return path.startswith(pattern) if pattern.endswith("/") else fnmatch.fnmatchcase(path, pattern)


def rule_hits(r: dict, path: str) -> bool:
    if "_prefixes" in r:   # stages.rw_full_paths' own test: a prefix, or a file name anywhere
        if any(path == p or path.startswith(p) for p in r["_prefixes"]) or path.rsplit("/", 1)[-1] in r["_names"]:
            return True
    return any(matches(p, path) for p in r.get("match", []))


def stages_of(path: str, m: dict) -> tuple[set, list[str], bool]:
    """(stages, rule names, whole workspace) for one path. Exclusive rules win, then named ones, then a fallback;
    no rule at all is every stage and the whole workspace (fail closed)."""
    hit = [r for r in m.get("rule", []) if rule_hits(r, path)]
    always = [r for r in hit if r.get("always")]   # e.g. RW_FULL_PATHS: no other rule may drop it
    hit = [r for r in hit if not r.get("always")]
    for keep in (lambda r: r.get("exclusive"), lambda r: not r.get("fallback")):
        if any(keep(r) for r in hit):
            hit = [r for r in hit if keep(r)]
            break
    if always and all(r.get("fallback") for r in hit):
        hit = []
    hit += always
    if not hit:
        return set(ALL), [UNMAPPED], True
    return {s for r in hit for s in r["stages"]}, [r.get("name", "?") for r in hit], any(r.get("workspace") for r in hit)


def crate_of(path: str, repo: Path) -> str | None:
    """The package a path belongs to: the nearest Cargo.toml with a [package] above it, or None. (A fixture
    directory with its own [package] manifest would name the fixture, not the crate holding it.)"""
    d = (repo / path).parent
    while d != repo and repo in d.parents:
        try:
            return tomllib.loads((d / "Cargo.toml").read_text())["package"]["name"]
        except (OSError, KeyError, tomllib.TOMLDecodeError):
            d = d.parent
    return None


A_TEST = r"#\[([A-Za-z0-9_]+::)*[A-Za-z0-9_]*test[A-Za-z0-9_]*[](]|proptest!|harness *= *false"   # git grep -E; not #[cfg(test)]


def testless(repo: Path, commit: str, files: list[str]) -> list[str]:
    """The crates that own these files and hold no test at all in `commit`. A check of a change to one is red whatever it
    does (smoke.ran_nothing), and a group with it too: said before it runs. Only a warning, so a git that fails says nothing."""
    def git(*args):
        return subprocess.run(["git", "-C", str(repo), *args], capture_output=True, text=True)
    m, manifest, bare = load(), {}, {}
    for f in files:
        d = Path(f).parent
        while d != Path(".") and "[package]" not in manifest.setdefault(d, git("show", "%s:%s/Cargo.toml" % (commit, d.as_posix())).stdout):
            d = d.parent
        if d != Path(".") and d not in bare and "suites" in stages_of(f, m)[0]:
            bare[d] = git("grep", "-qE", A_TEST, commit, "--", d.as_posix()).returncode == 1
    names = {d: re.search(r'^name\s*=\s*"([^"]+)"', manifest[d], re.M) for d, none in bare.items() if none}
    return sorted(n[1] if n else d.name for d, n in names.items())


def reverse_deps(crates: set, metadata: dict | None) -> set:
    """crates plus every workspace member that depends on one of them, transitively (path dependencies)."""
    if not metadata:
        return set(crates)
    members = set(metadata.get("workspace_members", []))
    pkgs = [p for p in metadata.get("packages", []) if p.get("id") in members] or metadata.get("packages", [])
    users = {}
    for p in pkgs:
        for dep in p.get("dependencies", []):
            if dep.get("path"):
                users.setdefault(dep["name"], set()).add(p["name"])
    out, todo = set(crates), list(crates)
    while todo:
        for u in users.get(todo.pop(), ()):
            if u not in out:
                out.add(u)
                todo.append(u)
    return out


def lock_crates(old: str, new: str, members: set) -> set | None:
    """The workspace members whose tree holds a package entry that differs between two Cargo.lock texts, by either lock's
    edges. None, which is everybody, when something else differs, a name cannot be followed or no entry differs."""
    entries, users = [], {}
    try:
        for d in (tomllib.loads(old), tomllib.loads(new)):
            named, entry = {}, {}
            for q in d["package"]:
                named.setdefault(q["name"], []).append((q["name"], q["version"], q.get("source")))
            for q in d.pop("package"):
                k, deps = (q["name"], q["version"], q.get("source")), []
                for dep in q.get("dependencies", []):   # "name", "name version" or "name version (source)": as short as is clear
                    n, v, src = (dep.split(" ") + [None, None])[:3]
                    one, = (x for x in named[n] if v in (None, x[1]) and src in (None, "(%s)" % x[2]))
                    deps.append(one)
                    users.setdefault(one, set()).add(k)
                entry[k] = dict(q, dependencies=sorted(deps, key=str))
            entries.append((entry, d))
    except (tomllib.TOMLDecodeError, KeyError, ValueError, AttributeError):
        return None
    (a, rest_a), (b, rest_b) = entries
    seen = {k for k in a.keys() | b.keys() if a.get(k) != b.get(k)}
    if rest_a != rest_b or not seen:
        return None
    todo = list(seen)
    while todo:
        new_users = users.get(todo.pop(), set()) - seen
        seen |= new_users
        todo += new_users
    return {n for n, _, src in seen if src is None} & members


def manifest_crates(path: str, repo: Path, revs: tuple, members: set) -> set | None:
    """The crates a changed manifest reaches, before those that use them; None is the whole workspace. A suite is built with
    `-p` its crate alone, so a member's own Cargo.toml reaches that member and its users; what it does to the lock, the lock says."""
    old, new = (subprocess.run(["git", "-C", str(repo), "show", "%s:%s" % (r, path)], capture_output=True, text=True) for r in revs)
    if old.returncode or new.returncode:   # a crate that comes or goes changes the workspace itself
        return None
    if path == "Cargo.lock":
        return lock_crates(old.stdout, new.stdout, members)
    own = crate_of(path, repo)
    return {own} if path.endswith("/Cargo.toml") and own in members else None


def suite_cmds(crates: set, m: dict, metadata: dict | None) -> list[dict]:
    """[{crate, args, window_args}]: every test target of each crate (lib, bins, integration tests); targets that
    open a window (`window_tests` in paths.toml) go in window_args for the serial phase."""
    targets = {p["name"]: p.get("targets", []) for p in (metadata or {}).get("packages", [])}
    out = []
    for crate in sorted(crates):
        conf = (m.get("crate") or {}).get(crate, {})
        feats = " --features " + ",".join(conf["features"]) if conf.get("features") else ""
        base = "test -p %s%s" % (crate, feats)
        ts = targets.get(crate)
        if ts is None:
            out.append({"crate": crate, "args": base, "window_args": None})
            continue
        kinds = {k for t in ts for k in t.get("kind", [])}
        win = conf.get("window_tests")
        tests = sorted(t["name"] for t in ts if "test" in t.get("kind", []))
        lane_t = [t for t in tests if not (win and fnmatch.fnmatchcase(t, win))]
        win_t = [t for t in tests if t not in lane_t]
        lane = (["--lib"] if kinds & {"lib", "rlib", "cdylib", "staticlib", "proc-macro"} else []) + \
               (["--bins"] if "bin" in kinds else []) + ["--test %s" % t for t in lane_t]
        out.append({"crate": crate, "args": base + " " + " ".join(lane) if lane else None, "shards": conf.get("shards", 1),
                    "window_args": base + " " + " ".join("--test %s" % t for t in win_t) if win_t else None})
    return [s for s in out if s["args"] or s["window_args"]]


def window_tests(wt: Path, m: dict | None = None) -> list[tuple[str, str, list[str]]]:
    """[(crate, cargo args, test names)]: every test that opens a real window (`window_tests` in paths.toml), by its file."""
    out = []
    for crate, conf in ((m or load()).get("crate") or {}).items():
        if conf.get("window_tests"):
            names = sorted(p.stem for p in (wt / "crates" / crate / "tests").glob(conf["window_tests"] + ".rs"))
            feats = " --features " + ",".join(conf["features"]) if conf.get("features") else ""
            out.append((crate, "test -p %s%s %s" % (crate, feats, " ".join("--test %s" % t for t in names)), names))
    return out


def plan(files: list[str], repo: Path, m: dict | None = None, metadata: dict | None = None, revs: tuple | None = None) -> dict:
    """revs: the (base, head) of the change; without it a manifest or the lock takes the whole workspace."""
    m = m or load()
    ids = set((metadata or {}).get("workspace_members", []))
    members = {p["name"] for p in (metadata or {}).get("packages", []) if p.get("id") in ids or not ids}
    stages, why, touched, workspace, owned = set(), {}, set(), False, set()
    for f in files:
        st, names, ws = stages_of(f, m)
        if any(r.get("crate_suites") for r in m.get("rule", []) if r.get("name") in names) and crate_of(f, repo):
            st = st | {"suites"}
        stages |= st
        why[f] = names
        reached = manifest_crates(f, repo, revs, members) if ws and revs and metadata and names != [UNMAPPED] else None
        workspace |= ws and reached is None
        touched |= reached or set()
        own = {c for r in m.get("rule", []) if r.get("name") in names for c in r.get("crates", [])}
        if own:   # a rule's own `crates`: code tested through the crates that use it (vendored, fixtures)
            touched |= own
            owned |= own
        elif "suites" in st and crate_of(f, repo):
            touched.add(crate_of(f, repo))
    if workspace and metadata:
        touched = members
    crates = reverse_deps(touched, metadata) if "suites" in stages else set()
    # crates whose own files changed: only these must run tests (a whole-workspace or reverse-dependency sweep may run 0)
    edited = {c for c in (crate_of(f, repo) for f in files) if c} | owned   # a rule's own crates test its files
    return {"files": len(files), "stages": sorted(stages), "smoke": [s for s in SMOKE if s in stages],
            "tip_gate": sorted(s for s in stages if s not in SMOKE and s != "ci"), "workspace": workspace,
            "touched": sorted(touched), "edited": sorted(edited), "suites": suite_cmds(crates, m, metadata), "why": why}


def span(repo: Path, base: str, head: str) -> tuple:
    """`revs` for plan: what `changed` compares, the head with the commit where it left the base."""
    r = subprocess.run(["git", "-C", str(repo), "merge-base", base, head], capture_output=True, text=True, check=True)
    return r.stdout.strip(), head


def changed(repo: Path, base: str, head: str) -> list[str]:
    """A moved file counts at both its places: the crate that lost it is tested too."""
    r = subprocess.run(["git", "-C", str(repo), "diff", "--name-only", "--no-renames", "%s...%s" % (base, head)],
                       capture_output=True, text=True, check=True)
    return [l for l in r.stdout.splitlines() if l.strip()]


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("plan")
    p.add_argument("base", nargs="?")
    p.add_argument("head", nargs="?")
    p.add_argument("--repo", default=str(HERE.parents[1]))
    p.add_argument("--files", nargs="+")
    p.add_argument("--metadata")
    a = ap.parse_args(argv)
    repo = Path(a.repo)
    files = a.files if a.files else changed(repo, a.base, a.head)
    md = json.loads(Path(a.metadata).read_text()) if a.metadata else None
    print(json.dumps(plan(files, repo, metadata=md, revs=None if a.files else span(repo, a.base, a.head)), indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main())
