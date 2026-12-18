"""Load JavaScript programs from parity-oracle case files and the eval-order generator."""

import json
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
GENERATOR = REPO / "tools" / "parity_oracle" / "gen_eval_order_cases.py"


def programs_in(path: Path) -> tuple[list[dict], int]:
    """Programs with a `js` string, and how many cases in the file had none."""
    data = json.loads(path.read_text(encoding="utf-8"))
    cases = data.get("cases")
    if not isinstance(cases, list):
        return [], 0
    programs = []
    skipped = 0
    for case in cases:
        if isinstance(case, dict) and isinstance(case.get("js"), str):
            name = case.get("name")
            programs.append(
                {
                    "source": path.name,
                    "name": name if isinstance(name, str) and name else path.name,
                    "js": case["js"],
                }
            )
        else:
            skipped += 1
    return programs, skipped


def load_corpus(directory: Path) -> tuple[list[dict], int]:
    """Every `*_cases.json` program under `directory`, plus a skip count."""
    programs = []
    skipped = 0
    for path in sorted(directory.glob("*_cases.json")):
        found, skipped_here = programs_in(path)
        programs.extend(found)
        skipped += skipped_here
    return programs, skipped


def generate_eval_order(count: int, dest: Path) -> list[dict]:
    """Run the eval-order generator and return its programs. Does not touch the repo copy."""
    dest.parent.mkdir(parents=True, exist_ok=True)
    proc = subprocess.run(
        [sys.executable, str(GENERATOR), str(count), str(dest)],
        cwd=REPO,
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        raise RuntimeError(proc.stderr.strip() or "eval-order generator failed")
    programs, _skipped = programs_in(dest)
    for program in programs:
        program["source"] = "gen_eval_order_cases.py"
    return programs
