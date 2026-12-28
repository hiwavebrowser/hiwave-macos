"""Run corpus programs on two shells and print one JSON object per difference.

An engine command is an argv prefix. The runner appends a file path. The file
is the expression wrapped in `print`, so the shell records the value. The
shell writes print entries, then `# ok` or `# throw <Name>`. Exit 0 is a
result, including a program that threw. A timeout, any other exit, or more
than a megabyte of output, or stdout with no final `# ok` or `# throw <Name>`
line, is an engine error. The same error on both sides is counted, not
reported as a difference. Exit 0 only when every program ran on both shells
and agreed. Exit 2 when nothing was compared or either error count is above 0.

    cargo build -p sg-engine
    python tools/sg-diff/sg_diff.py --left sg-shell --right node tools/sg/node_shell.js --corpus tools/parity_oracle
"""

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

from corpus import generate_eval_order, load_corpus, load_jetstream, load_test262_language

OUTPUT_CAP = 1_000_000
REPORT_CAP = 4096
SAVE_FILES = 200
SAVE_BYTES = 64 * 1024


def program(src: str) -> str:
    """Print the expression's completion value. The shell records the end."""
    return "print((\n" + src + "\n))\n"


def _has_end(text: str) -> bool:
    """True when stdout ends with `# ok` or `# throw <Name>`."""
    lines = [line for line in text.splitlines() if line]
    if not lines:
        return False
    end = lines[-1]
    return end == "# ok" or end.startswith("# throw ")


def clip(text: str) -> str:
    """Keep reported output inside REPORT_CAP bytes, with the real size marked."""
    raw = text.encode("utf-8")
    if len(raw) <= REPORT_CAP:
        return text
    shown = raw[:REPORT_CAP].decode("utf-8", "ignore")
    return f"{shown}…({len(raw)} bytes)"


def artifact_name(program_row: dict) -> str:
    raw = f"{program_row['source']}-{program_row['name']}.js"
    cleaned = "".join(ch if ch not in '<>:"/\\|?*' and ord(ch) >= 32 else "_" for ch in raw)
    return cleaned or "program.js"


def _close_out(proc: subprocess.Popen) -> None:
    if proc.stdout is not None:
        try:
            proc.stdout.close()
        except OSError:
            pass


def _stop(proc: subprocess.Popen) -> None:
    if proc.poll() is None:
        proc.kill()
    _close_out(proc)
    try:
        proc.wait(timeout=5)
    except subprocess.TimeoutExpired:
        pass


def run_engine(cmd: list[str], src: str, timeout: float) -> tuple[str, str | None]:
    """Return (stdout, error). `error` is set when the engine did not yield a result."""
    fd, path = tempfile.mkstemp(suffix=".js")
    proc = None
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as fh:
            fh.write(program(src))
        try:
            proc = subprocess.Popen(
                [*cmd, path],
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
                env={**os.environ, "TZ": "UTC"},
            )
        except OSError as err:
            return "", str(err)
        box: list[bytes] = []

        def reader() -> None:
            try:
                box.append(proc.stdout.read(OUTPUT_CAP + 1))
            except Exception:
                box.append(b"")

        thread = threading.Thread(target=reader, daemon=True)
        thread.start()
        thread.join(timeout)
        if thread.is_alive():
            _stop(proc)
            thread.join(timeout=5)
            return "", "timeout"
        data = box[0] if box else b""
        if len(data) > OUTPUT_CAP:
            _stop(proc)
            return "", "output too large"
        try:
            rc = proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            _stop(proc)
            return "", "timeout"
        if rc != 0:
            _close_out(proc)
            return "", f"exit {rc}"
        _close_out(proc)
        text = data.decode("utf-8", "replace")
        if not _has_end(text):
            return text, "no end line"
        return text, None
    finally:
        if proc is not None and proc.poll() is None:
            _stop(proc)
        try:
            os.unlink(path)
        except OSError:
            pass


def _save(out_dir: Path, program_row: dict, already: int) -> bool:
    raw = program_row["js"].encode("utf-8")
    if already >= SAVE_FILES or len(raw) > SAVE_BYTES:
        return False
    name = artifact_name(program_row)
    path = out_dir / name
    stem = Path(name).stem
    n = 2
    while path.exists():
        path = out_dir / f"{stem}-{n}.js"
        n += 1
    path.write_bytes(raw)
    return True


def compare_programs(
    programs: list[dict],
    left_cmd: list[str],
    right_cmd: list[str],
    timeout: float,
    out_dir: Path | None = None,
    unsupported_exit: int | None = None,
) -> tuple[list[dict], dict]:
    """Differences only. The same engine error on both sides is not a difference, nor is a program an engine says,
    by exiting with `unsupported_exit`, that it cannot run yet."""
    rows = []
    unsupported = 0
    engine_errors = 0
    both_errors = 0
    saved = 0
    dropped = 0
    if out_dir is not None:
        out_dir.mkdir(parents=True, exist_ok=True)
    for program_row in programs:
        left, left_error = run_engine(left_cmd, program_row["js"], timeout)
        right, right_error = run_engine(right_cmd, program_row["js"], timeout)
        if unsupported_exit is not None and f"exit {unsupported_exit}" in (left_error, right_error):
            unsupported += 1
            continue
        if left_error and right_error and left_error == right_error:
            both_errors += 1
            continue
        if not (left_error or right_error or left != right):
            continue
        if left_error or right_error:
            engine_errors += 1
        row = {
            "source": program_row["source"],
            "name": program_row["name"],
            "left": clip(left),
            "right": clip(right),
        }
        if left_error:
            row["left_error"] = left_error
        if right_error:
            row["right_error"] = right_error
        rows.append(row)
        if out_dir is not None:
            if _save(out_dir, program_row, saved):
                saved += 1
            else:
                dropped += 1
    summary = {
        "compared": len(programs) - unsupported,
        "differences": len(rows),
        "engine_errors": engine_errors,
        "both_errors": both_errors,
    }
    if unsupported_exit is not None:
        summary["unsupported"] = unsupported
    if out_dir is not None:
        summary["saved"] = saved
        summary["dropped"] = dropped
    return rows, summary


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Report programs two engines disagree on")
    parser.add_argument("--left", nargs="+", required=True, help="engine command, file path appended")
    parser.add_argument("--right", nargs="+", required=True, help="engine command, file path appended")
    parser.add_argument("--corpus", type=Path, required=True, help="directory of *_cases.json")
    parser.add_argument("--test262", type=Path, help="test262 suite root to include test/language/**/*.js")
    parser.add_argument("--jetstream", type=Path, help="JetStream directory to include *.js workloads")
    parser.add_argument("--generate", type=int, default=0, help="extra programs from the eval-order generator")
    parser.add_argument("--limit", type=int, default=0, help="run at most this many programs")
    parser.add_argument("--timeout", type=float, default=10.0)
    parser.add_argument(
        "--unsupported-exit",
        type=int,
        help="an engine exiting with this status cannot run the program yet: counted apart, not compared",
    )
    parser.add_argument("--out", type=Path, help="directory for programs that differ")
    args = parser.parse_args(argv)

    started = time.monotonic()
    programs, skipped = load_corpus(args.corpus)
    if args.test262 is not None:
        programs.extend(load_test262_language(args.test262))
    if args.jetstream is not None:
        programs.extend(load_jetstream(args.jetstream))
    generated = None
    try:
        if args.generate:
            generated = Path(tempfile.mkdtemp())
            programs.extend(generate_eval_order(args.generate, generated / "eval_order_cases.json"))
        if args.limit:
            programs = programs[: args.limit]
        if not programs:
            print("no programs compared", file=sys.stderr)
            return 2
        rows, summary = compare_programs(programs, args.left, args.right, args.timeout, args.out, args.unsupported_exit)
    finally:
        if generated is not None:
            shutil.rmtree(generated, ignore_errors=True)
    summary["skipped"] = skipped
    summary["elapsed_s"] = round(time.monotonic() - started, 3)
    out = sys.stdout
    if hasattr(out, "reconfigure"):
        out.reconfigure(encoding="utf-8", newline="\n")
    for row in rows:
        print(json.dumps(row, ensure_ascii=False), file=out)
    print(json.dumps(summary), file=out)
    if summary["differences"]:
        return 1
    if not summary["compared"]:
        print("no programs compared", file=sys.stderr)
        return 2
    if summary["both_errors"] or summary["engine_errors"]:
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
