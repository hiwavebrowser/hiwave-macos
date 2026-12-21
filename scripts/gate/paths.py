#!/usr/bin/env python3
"""paths.toml: which checks a change can affect, from the paths it changes (review/gate redesign, 2026-12-21).

    paths.py plan <base> <head> [--repo DIR]     the plan as JSON: stages, crates and their suite commands
    paths.py plan --files a b c                  the same for a list of paths

Used by the pre-merge smoke (smoke.py); the scheduled tip gate reads the same map.
"""
from __future__ import annotations

import argparse
import fnmatch
import json
import subprocess
import sys
import tomllib
from pathlib import Path

HERE = Path(__file__).resolve().parent
MAP = HERE / "paths.toml"
ALL = ("suites", "startup", "realwindow", "board", "campaign", "wpt", "test262", "js_suites", "rs_pair_replay")
KNOWN = ("ci",) + ALL
SMOKE = ("suites", "startup", "realwindow")   # what the pre-merge smoke runs; the rest is the tip gate's


class MapError(ValueError):
    pass


def load(path: Path = MAP) -> dict:
    d = tomllib.loads(Path(path).read_text())
    for i, r in enumerate(d.get("rule", [])):
        if not r.get("match") or not r.get("stages"):
            raise MapError("rule[%d] %s: needs match and stages" % (i, r.get("name", "")))
        bad = [s for s in r["stages"] if s not in KNOWN]
        if bad:
            raise MapError("rule[%d] %s: unknown stage(s) %s" % (i, r.get("name", ""), bad))
    return d


def matches(pattern: str, path: str) -> bool:
    return path.startswith(pattern) if pattern.endswith("/") else fnmatch.fnmatchcase(path, pattern)


def stages_of(path: str, m: dict) -> tuple[set, list[str]]:
    """(stages, names of the rules that matched) for one path; every stage when no rule matches (fail closed)."""
    hit = [r for r in m.get("rule", []) if any(matches(p, path) for p in r["match"])]
    if any(r.get("exclusive") for r in hit):
        hit = [r for r in hit if r.get("exclusive")]
    if not hit:
        return set(ALL), ["(no rule: every stage)"]
    return {s for r in hit for s in r["stages"]}, [r.get("name", "?") for r in hit]


def crate_of(path: str, repo: Path) -> str | None:
    """The package name of the crate a path under crates/<dir>/ belongs to (its Cargo.toml), or None."""
    parts = path.split("/")
    if len(parts) < 3 or parts[0] != "crates":
        return None
    toml = repo / "crates" / parts[1] / "Cargo.toml"
    try:
        return tomllib.loads(toml.read_text())["package"]["name"]
    except (OSError, KeyError, tomllib.TOMLDecodeError):
        return parts[1]


def module_filter(path: str) -> str | None:
    """The libtest filter for a touched engine file: its stem (foo_tests.rs -> foo_tests); None for lib.rs / mod.rs
    and anything not a .rs file under src/ (the whole suite then runs)."""
    p = Path(path)
    if p.suffix != ".rs" or "src" not in p.parts or p.stem in ("lib", "mod", "main"):
        return None
    return p.stem


def suite_cmds(touched: dict, m: dict) -> list[dict]:
    """[{crate, args, filters}] for the crates whose files changed (touched: crate -> [paths])."""
    out = []
    for crate in sorted(touched):
        conf = (m.get("crate") or {}).get(crate, {})
        args = conf.get("args", "test -p %s" % crate)
        filters = []
        if conf.get("filter") == "touched":
            fs = [module_filter(p) for p in touched[crate]]
            filters = [] if None in fs else sorted(set(fs))
        out.append({"crate": crate, "args": args, "filters": filters})
    return out


def plan(files: list[str], repo: Path, m: dict | None = None) -> dict:
    m = m or load()
    stages, why, touched = set(), {}, {}
    for f in files:
        st, names = stages_of(f, m)
        stages |= st
        why[f] = names
        c = crate_of(f, repo)
        if c and "suites" in st:
            touched.setdefault(c, []).append(f)
        for r in m.get("rule", []):   # a rule's own `crates`: vendored code tested through its users
            if r.get("crates") and r.get("name") in names:
                for name in r["crates"]:
                    touched.setdefault(name, []).append("(%s)" % f)
    return {"files": len(files), "stages": sorted(stages), "smoke": [s for s in SMOKE if s in stages],
            "tip_gate": sorted(s for s in stages if s not in SMOKE and s != "ci"),
            "suites": suite_cmds(touched, m) if "suites" in stages else [], "why": why}


def changed(repo: Path, base: str, head: str) -> list[str]:
    r = subprocess.run(["git", "-C", str(repo), "diff", "--name-only", "%s...%s" % (base, head)],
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
    a = ap.parse_args(argv)
    repo = Path(a.repo)
    files = a.files if a.files else changed(repo, a.base, a.head)
    print(json.dumps(plan(files, repo), indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main())
