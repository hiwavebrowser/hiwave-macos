"""Run the sg-diff corpus and write a dated triage table.

The table goes under --out-root, which must sit outside the repo. A later run
exits 1 when a difference name is absent from the last saved table.

    bash tools/sg-diff/nightly.sh --out-root /tmp/sg-diff-nightly
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

from corpus import load_corpus
from sg_diff import compare_programs
from triage import report

REPO = Path(__file__).resolve().parents[2]


def default_left() -> list[str]:
    name = "sg-shell.exe" if os.name == "nt" else "sg-shell"
    return [str(REPO / "target" / "debug" / name)]


def default_right() -> list[str]:
    return ["node", str(REPO / "tools" / "sg" / "node_shell.js")]


def outside_repo(path: Path) -> bool:
    try:
        path.resolve().relative_to(REPO.resolve())
    except ValueError:
        return True
    return False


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
    parser.add_argument("--timeout", type=float, default=10.0)
    parser.add_argument("--left", nargs="+")
    parser.add_argument("--right", nargs="+")
    args = parser.parse_args(argv)

    out_root = args.out_root
    if not outside_repo(out_root):
        print("nightly: --out-root must be outside the repo", file=sys.stderr)
        return 2

    if not args.skip_build:
        build = subprocess.run(
            ["cargo", "build", "-p", "sg-engine"],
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
    (out_root / "last.json").write_text(
        json.dumps({"date": date, "names": names}, indent=2) + "\n",
        encoding="utf-8",
    )
    print(json.dumps({"date": date, "summary": summary, "new": new}))
    if new:
        print("nightly: new differences: " + ", ".join(new), file=sys.stderr)
        return 1
    if summary.get("engine_errors") or summary.get("both_errors"):
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
