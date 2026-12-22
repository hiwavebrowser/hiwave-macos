#!/usr/bin/env python3
"""The Node packages of tools/parity_oracle (Playwright, pixelmatch, pngjs), installed from its lockfile.

    python3 scripts/node_deps.py fill       with the network: put the locked packages in this machine's npm cache
    python3 scripts/node_deps.py install    without the network: install them from that cache if any is missing
    python3 scripts/node_deps.py check      exit 1 and name what is missing

Run `fill` once per machine and again after a change to package-lock.json. The gate runs `install` on its
checkout, so no test fetches anything: with a package missing from the cache it stops and names `fill`.
"""

import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ORACLE = Path("tools/parity_oracle")
NPM_CI = ["npm", "ci", "--ignore-scripts", "--omit=optional", "--no-audit", "--no-fund", "--loglevel=error"]
TIMEOUT_S = 300


def missing(repo) -> list:
    """The packages (name and version) in the lockfile that are not installed at that version.

    Optional packages are left out, here and at the install: the only one, fsevents, watches files for a dev server.
    """
    oracle = Path(repo) / ORACLE
    if not (oracle / "package-lock.json").exists():
        return []   # a checkout without the Chrome tools
    out = []
    for path, want in json.loads((oracle / "package-lock.json").read_text())["packages"].items():
        if not path or want.get("optional"):
            continue
        try:
            have = json.loads((oracle / path / "package.json").read_text())["version"]
        except (OSError, ValueError, KeyError):
            have = None
        if have != want["version"]:
            out.append("%s %s" % (path.rsplit("node_modules/", 1)[-1], want["version"]))
    return out


def npm_ci(cwd, *extra) -> str:
    """Runs `npm ci` in `cwd`; returns "" or why it failed."""
    try:
        r = subprocess.run([*NPM_CI, *extra], cwd=cwd, capture_output=True, text=True, timeout=TIMEOUT_S)
    except FileNotFoundError:
        return "npm is not installed"
    except subprocess.TimeoutExpired:
        return "npm ci took over %d s" % TIMEOUT_S
    return "" if r.returncode == 0 else (r.stderr.strip() or "npm ci exit %d" % r.returncode)[-600:]


def install(repo) -> str:
    """Installs what is missing, from the cache only. Returns "" when all packages are in place, or the problem."""
    if not missing(repo):
        return ""
    why = npm_ci(Path(repo) / ORACLE, "--offline")
    left = missing(repo)
    if why or left:
        return "Node packages are not in this machine's npm cache; run `python3 scripts/node_deps.py fill` (%s)" % (
            why or "missing: " + ", ".join(left)
        )
    return ""


def fill(repo) -> str:
    """Downloads the locked packages into the npm cache, through an install in a temporary folder."""
    with tempfile.TemporaryDirectory() as tmp:
        for name in ("package.json", "package-lock.json"):
            shutil.copy2(Path(repo) / ORACLE / name, tmp)
        return npm_ci(tmp)


def main(argv) -> int:
    repo = Path(__file__).resolve().parents[1]
    if argv == ["check"]:
        problem = ", ".join(missing(repo))
    elif argv == ["install"]:
        problem = install(repo)
    elif argv == ["fill"]:
        problem = fill(repo)
    else:
        print(__doc__, file=sys.stderr)
        return 2
    print("node packages: %s" % (problem or "ok"))
    return 1 if problem else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
