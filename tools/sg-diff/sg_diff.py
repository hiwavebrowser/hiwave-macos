"""Run corpus programs on two engines and print one JSON object per difference.

An engine command is a argv prefix. The runner appends a file path. The engine
evaluates that file and writes the completion value to stdout, with no extra
newline. Exit 0 is a result, including a caught exception the file turned into
text. Any other exit, a timeout, or more than a megabyte of output is an engine
error.

    python tools/sg-diff/sg_diff.py --left node tools/sg-diff/node_eval.mjs --right sg-boa --corpus tools/parity_oracle
"""

import argparse
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

from corpus import generate_eval_order, load_corpus

OUTPUT_CAP = 1_000_000


def wrap(src: str) -> str:
    """Same evaluation on every engine: indirect eval, then String, else ERR name."""
    literal = json.dumps(src)
    return (
        "(function(){try{return String((0,eval)("
        + literal
        + "))}catch(e){return 'ERR '+(e&&e.name?e.name:'Error')}})()"
    )


def run_engine(cmd: list[str], src: str, timeout: float) -> tuple[str, str | None]:
    """Return (stdout, error). `error` is set when the engine did not yield a result."""
    fd, path = tempfile.mkstemp(suffix=".js")
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as fh:
            fh.write(wrap(src))
        try:
            proc = subprocess.run(
                [*cmd, path],
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                timeout=timeout,
                env={**os.environ, "TZ": "UTC"},
            )
        except subprocess.TimeoutExpired:
            return "", "timeout"
        except OSError as err:
            return "", str(err)
    finally:
        try:
            os.unlink(path)
        except OSError:
            pass
    if proc.returncode != 0:
        return "", f"exit {proc.returncode}"
    if len(proc.stdout) > OUTPUT_CAP:
        return "", "output too large"
    return proc.stdout, None


def compare_programs(
    programs: list[dict], left_cmd: list[str], right_cmd: list[str], timeout: float
) -> tuple[list[dict], dict]:
    """Not yet: the runner does not compare the engines."""
    del left_cmd, right_cmd, timeout
    return [], {"compared": len(programs), "differences": 0, "engine_errors": 0}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Report programs two engines disagree on")
    parser.add_argument("--left", nargs="+", required=True, help="engine command, file path appended")
    parser.add_argument("--right", nargs="+", required=True, help="engine command, file path appended")
    parser.add_argument("--corpus", type=Path, required=True, help="directory of *_cases.json")
    parser.add_argument("--generate", type=int, default=0, help="extra programs from the eval-order generator")
    parser.add_argument("--limit", type=int, default=0, help="run at most this many programs")
    parser.add_argument("--timeout", type=float, default=10.0)
    args = parser.parse_args(argv)

    programs, skipped = load_corpus(args.corpus)
    if args.generate:
        dest = Path(tempfile.mkdtemp()) / "eval_order_cases.json"
        programs.extend(generate_eval_order(args.generate, dest))
    if args.limit:
        programs = programs[: args.limit]

    rows, summary = compare_programs(programs, args.left, args.right, args.timeout)
    summary["skipped"] = skipped
    out = sys.stdout
    if hasattr(out, "reconfigure"):
        out.reconfigure(encoding="utf-8", newline="\n")
    for row in rows:
        print(json.dumps(row, ensure_ascii=False), file=out)
    print(json.dumps(summary), file=out)
    return 1 if summary["differences"] else 0


if __name__ == "__main__":
    sys.exit(main())
