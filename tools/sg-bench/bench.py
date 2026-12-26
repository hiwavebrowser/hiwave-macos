#!/usr/bin/env python3
"""sg-bench: run workload files through engine commands and append one JSONL line per (workload, engine) run.

An engine is a command that runs one workload file and prints, as its last line of standard output, a JSON object with
`iteration_ms` (one number per timed iteration) and optionally `work_counters` (an object of counts). The two harnesses that
already do this are `crates/rustkit-js/examples/jsbench.rs` and `docs/diagnostics/2026-11-15/jsbench.mjs`; a later engine only has
to print the same line. `{file}` in the command stands for the workload path.

    python3 tools/sg-bench/bench.py --out results.jsonl --min-free-gb 40 \\
        --engine boa='target/release/examples/jsbench --iterations 5 {file}' \\
        --engine v8-interp='node --jitless docs/diagnostics/2026-11-15/jsbench.mjs --iterations 7 {file}' \\
        tools/sg-bench/micro/*.js

Counters decide; wall-clock is only reported. Results are small (about 1 KB a line) and are kept; raw output is not. The run
refuses to start when the disk holding `--out` has less than `--min-free-gb` free: a benchmark must not be what fills a disk.
"""
import argparse
import datetime
import json
import os
import platform
import shlex
import shutil
import statistics
import subprocess
import sys
import time

DEFAULT_MIN_FREE_GB = 60  # the smaller of the two seats' floors; a seat with a different floor passes its own
AFTERMATH_MIN_FREE_GB = 150
RETENTION_DAYS = 7
GATE_STATE_SG_BENCH = os.path.expanduser("~/Repos/gate-state/sg-bench")


def default_min_free_gb(host=None):
    """Return 150 GB on Aftermath hosts, else DEFAULT_MIN_FREE_GB."""
    name = (host if host is not None else os.environ.get("HIWAVE_SEAT") or platform.node()).lower()
    return AFTERMATH_MIN_FREE_GB if "aftermath" in name else DEFAULT_MIN_FREE_GB


def prune_old_results(directory, retention_days=RETENTION_DAYS, now=None, keep=None):
    """Delete `sg-*.jsonl` files in `directory` older than `retention_days`, but not `keep`. Returns removed paths."""
    if retention_days < 0 or not os.path.isdir(directory):
        return []
    cutoff = (time.time() if now is None else now) - retention_days * 86400
    removed = []
    for entry in os.scandir(directory):
        if (
            not entry.is_file(follow_symlinks=False)
            or not entry.name.startswith("sg-")
            or not entry.name.endswith(".jsonl")
            or (keep and os.path.abspath(entry.path) == os.path.abspath(keep))
        ):
            continue
        try:
            if entry.stat(follow_symlinks=False).st_mtime < cutoff:
                os.unlink(entry.path)
                removed.append(entry.path)
        except OSError:
            continue
    return removed


def free_gb(path):
    return shutil.disk_usage(path).free / 1e9


def check_disk(path, min_free_gb):
    """Refuse (return the reason) when the disk holding `path` is below the floor; None when fine."""
    probe = path if os.path.isdir(path) else (os.path.dirname(os.path.abspath(path)) or ".")
    have = free_gb(probe)
    if have < min_free_gb:
        return f"refusing to run: {have:.1f} GB free on the disk of {probe}, floor is {min_free_gb} GB"
    return None


def git_sha(cwd):
    try:
        return subprocess.run(["git", "rev-parse", "--short=9", "HEAD"], cwd=cwd, capture_output=True, text=True, timeout=20).stdout.strip()
    except (OSError, subprocess.SubprocessError):
        return ""


def steady(iteration_ms):
    """The median of iterations 2..N (the first is load and warm-up); of the only iteration when there is just one."""
    rest = iteration_ms[1:] or iteration_ms
    return round(statistics.median(rest), 3)


def run_one(command, path, timeout):
    argv = [a.replace("{file}", path) for a in shlex.split(command, posix=(os.name != "nt"))]
    try:
        p = subprocess.run(argv, capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        return {"error": f"timeout after {timeout}s"}
    except OSError as e:
        return {"error": f"cannot run: {e}"}
    if p.returncode != 0:
        lines = (p.stderr or p.stdout).strip().splitlines()
        return {"error": (lines[-1] if lines else f"exit {p.returncode}")[:300]}
    lines = p.stdout.strip().splitlines()
    try:
        r = json.loads(lines[-1])
    except (IndexError, ValueError):
        return {"error": "the engine's last output line is not JSON"}
    if not isinstance(r.get("iteration_ms"), list) or not r["iteration_ms"]:
        return {"error": "no iteration_ms in the engine's result"}
    return r


def record(workload, engine, result, sha):
    uname = platform.uname()
    line = {
        "schema": 1,
        "workload": workload,
        "engine": engine,
        "date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "git": sha,
        "host": {"cpus": os.cpu_count(), "os": uname.release, "machine": uname.machine},
    }
    if "error" in result:
        line["error"] = result["error"]
    else:
        its = [round(float(x), 3) for x in result["iteration_ms"]]
        line.update({"iterations": len(its), "iteration_ms": its, "steady_ms": steady(its)})
        if isinstance(result.get("work_counters"), dict):
            line["work_counters"] = result["work_counters"]
        if isinstance(result.get("load_work_counters"), dict):
            line["load_work_counters"] = result["load_work_counters"]
        if "gc_final_live_bytes" in result and (
            result["gc_final_live_bytes"] is None or isinstance(result["gc_final_live_bytes"], int)
        ):
            line["gc_final_live_bytes"] = result["gc_final_live_bytes"]
    return line


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--out", required=True, help="JSONL file to append to")
    ap.add_argument("--engine", action="append", default=[], metavar="NAME=COMMAND", help="repeatable; {file} is the workload path")
    ap.add_argument("--min-free-gb", type=float, default=default_min_free_gb())
    ap.add_argument("--prune-days", type=int, default=None, help=f"delete sg-*.jsonl beside --out that are older; without it only in gate-state/sg-bench, after {RETENTION_DAYS} days")
    ap.add_argument("--timeout", type=int, default=1800, help="seconds per run")
    ap.add_argument("workloads", nargs="+")
    a = ap.parse_args(argv)
    engines = []
    for spec in a.engine:
        name, sep, command = spec.partition("=")
        if not sep or not name or not command:
            ap.error(f"--engine wants NAME=COMMAND, got {spec!r}")
        engines.append((name, command))
    if not engines:
        ap.error("at least one --engine")
    refusal = check_disk(a.out, a.min_free_gb)
    if refusal:
        print(refusal, file=sys.stderr)
        return 3
    out_dir = os.path.dirname(os.path.abspath(a.out)) or "."
    if a.prune_days is not None or os.path.abspath(out_dir) == os.path.abspath(GATE_STATE_SG_BENCH):
        days = RETENTION_DAYS if a.prune_days is None else a.prune_days
        for path in prune_old_results(out_dir, retention_days=days, keep=a.out):
            print(f"removed {path}: older than {days} days", file=sys.stderr)
    sha = git_sha(os.path.dirname(os.path.abspath(__file__)))
    failed = 0
    with open(a.out, "a") as out:
        for path in a.workloads:
            workload = os.path.splitext(os.path.basename(path))[0]
            for name, command in engines:
                line = record(workload, name, run_one(command, path, a.timeout), sha)
                failed += "error" in line
                out.write(json.dumps(line, sort_keys=True) + "\n")
                out.flush()
                print(workload, name, line.get("steady_ms", line.get("error")), file=sys.stderr, flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
