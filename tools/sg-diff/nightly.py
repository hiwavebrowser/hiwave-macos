"""Run the sg-diff corpus and write a dated triage table.

The table goes under --out-root, which must sit outside the repo. A later run
exits 1 when a difference name is absent from the last saved table, and keeps
the previous baseline until `--accept` is passed.

    bash tools/sg-diff/nightly.sh --out-root /tmp/sg-diff-nightly
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

from corpus import load_corpus
from sg_diff import compare_programs
from triage import report

REPO = Path(__file__).resolve().parents[2]
GATE_BUSY_SH = REPO / "scripts" / "gate" / "gate_busy.sh"
GATE_BUSY_DIR_RE = re.compile(r"^GATE_BUSY_DIR=\$\{GATE_BUSY_DIR:-([^}]+)\}", re.MULTILINE)
DATE_DIR_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
DEFAULT_KEEP = 14
DEFAULT_BUILD_JOBS = 4


def default_gate_dir() -> Path:
    """Resolve GATE_BUSY_DIR from env or `scripts/gate/gate_busy.sh` (single source of truth)."""
    env = os.environ.get("GATE_BUSY_DIR")
    if env:
        return Path(env)
    if GATE_BUSY_SH.is_file():
        m = GATE_BUSY_DIR_RE.search(GATE_BUSY_SH.read_text(encoding="utf-8", errors="replace"))
        if m:
            return Path(m.group(1).strip())
    raise RuntimeError(f"cannot resolve GATE_BUSY_DIR from env or {GATE_BUSY_SH}")


def default_left() -> list[str]:
    name = "sg-shell.exe" if os.name == "nt" else "sg-shell"
    target = Path(os.environ.get("CARGO_TARGET_DIR") or (REPO / "target"))
    return [str(target / "debug" / name)]


def default_right() -> list[str]:
    return ["node", str(REPO / "tools" / "sg" / "node_shell.js")]


def outside_repo(path: Path) -> bool:
    try:
        path.resolve().relative_to(REPO.resolve())
    except ValueError:
        return True
    return False


def check_gate_idle(gate_dir: Path | None = None) -> str | None:
    """Return a refusal reason if `gate.busy` or `gate.handed` exists in `gate_dir`.

    Note: batch gates do not raise `gate.busy`; schedule the nightly build as an
    aftermath lane job so it automatically yields to every gate.
    """
    root = gate_dir if gate_dir is not None else default_gate_dir()
    for marker in ("gate.busy", "gate.handed"):
        if (root / marker).exists():
            return f"gate marker present: {root / marker}"
    return None


def prune_dated_dirs(out_root: Path, keep: int = DEFAULT_KEEP) -> list[Path]:
    """Delete oldest YYYY-MM-DD directories under `out_root`, keeping the newest `keep`."""
    if keep < 0 or not out_root.is_dir():
        return []
    dated = sorted(p for p in out_root.iterdir() if p.is_dir() and not p.is_symlink() and DATE_DIR_RE.match(p.name))
    to_remove = dated[:-keep] if keep > 0 else dated
    removed = []
    for path in to_remove:
        shutil.rmtree(path)
        removed.append(path)
    return removed


def load_last_names(out_root: Path) -> set[str] | None:
    last = out_root / "last.json"
    if not last.is_file():
        return None
    data = json.loads(last.read_text(encoding="utf-8"))
    names = data.get("names")
    if not isinstance(names, list):
        return set()
    return {name for name in names if isinstance(name, str)}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Nightly sg-diff corpus run")
    parser.add_argument("--out-root", type=Path, required=True)
    parser.add_argument("--corpus", type=Path, default=REPO / "tools" / "parity_oracle")
    parser.add_argument("--date", default="")
    parser.add_argument("--skip-build", action="store_true")
    parser.add_argument("--accept", action="store_true", help="update last.json even when new differences appear")
    parser.add_argument("--keep", type=int, default=DEFAULT_KEEP, help="number of dated folders to retain")
    parser.add_argument("--jobs", type=int, default=int(os.environ.get("CARGO_BUILD_JOBS") or DEFAULT_BUILD_JOBS))
    parser.add_argument("--timeout", type=float, default=10.0)
    parser.add_argument("--left", nargs="+")
    parser.add_argument("--right", nargs="+")
    args = parser.parse_args(argv)

    out_root = args.out_root
    if not outside_repo(out_root):
        print("nightly: --out-root must be outside the repo", file=sys.stderr)
        return 2

    if not args.skip_build:
        busy = check_gate_idle()
        if busy is not None:
            print(f"nightly: skipping build ({busy})", file=sys.stderr)
            return 2
        build = subprocess.run(
            ["cargo", "build", "-p", "sg-engine", "-j", str(max(1, args.jobs))],
            cwd=REPO,
        )
        if build.returncode != 0:
            return build.returncode

    left = args.left or default_left()
    right = args.right or default_right()
    programs, skipped = load_corpus(args.corpus)
    rows, summary = compare_programs(programs, left, right, timeout=args.timeout)
    summary = dict(summary)
    summary["skipped"] = skipped

    date = args.date or datetime.now(timezone.utc).strftime("%Y-%m-%d")
    dated = out_root / date
    dated.mkdir(parents=True, exist_ok=True)
    (dated / "diffs.jsonl").write_text(
        "".join(json.dumps(row, ensure_ascii=False) + "\n" for row in rows),
        encoding="utf-8",
    )
    table = report(rows, top=50)
    (dated / "triage.json").write_text(json.dumps(table, indent=2) + "\n", encoding="utf-8")
    (dated / "summary.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")

    names = sorted({row.get("name", "") for row in rows if row.get("name")})
    previous = load_last_names(out_root)
    new = [] if previous is None else [name for name in names if name not in previous]
    has_errors = bool(summary.get("engine_errors") or summary.get("both_errors"))
    if args.accept or (not new and not has_errors):
        (out_root / "last.json").write_text(
            json.dumps({"date": date, "names": names}, indent=2) + "\n",
            encoding="utf-8",
        )
    prune_dated_dirs(out_root, keep=args.keep)
    print(json.dumps({"date": date, "summary": summary, "new": new}))
    if new and not args.accept:
        print("nightly: new differences: " + ", ".join(new), file=sys.stderr)
        return 1
    if has_errors:
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
