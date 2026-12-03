#!/usr/bin/env python3
"""paired.py: one paired session, base and candidate interleaved by round (perf-measurement track, Step 4).

    python3 tools/stress/paired.py --suite speedometer --engine hiwave-headless \\
        --base <binary> --cand <binary> [--pairs 5] [--session ID | --labels BASE CAND] [--out DIR] [-- run.py args...]

Round r runs both arms back to back, base first in odd rounds and candidate first in even ones, so the order of the
two runs cannot pose as a difference between them. Every run is one `run.py` call with `--label` and `--round r`;
`report.py --paired BASE CAND --control <file>` then judges the session on the per-round paired difference against
a base-vs-base control (the same binary under two labels, made with `report.py --make-control`).

Five pairs is the default: in the 2026-12-02 Speedometer control on Aftermath (10 rounds, one binary), 3-pair windows
called a workload apart in 5 of 8 windows and 5-pair windows in 1 of 6.

This runner does no machine sharing of its own: run it where nothing else runs, or from a job that waits for a quiet
machine (the Aftermath gate jobs do). A run that fails is recorded by run.py like any other and the report leaves its
round out.
"""
import argparse
import pathlib
import subprocess
import sys
import time

HERE = pathlib.Path(__file__).resolve().parent


def plan(pairs):
    """[(round, arm)]: base first in odd rounds, candidate first in even ones."""
    out = []
    for r in range(1, pairs + 1):
        arms = ("base", "cand") if r % 2 else ("cand", "base")
        out += [(r, a) for a in arms]
    return out


def default_labels(session):
    """Labels unique to one session (report.py pairs by label and round, so two sessions must never share labels)."""
    session = session or time.strftime("%Y%m%d-%H%M%S")
    return "base-" + session, "cand-" + session


def main(argv=None):
    argv = list(sys.argv[1:] if argv is None else argv)
    rest = []
    if "--" in argv:
        i = argv.index("--")
        argv, rest = argv[:i], argv[i + 1:]
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--suite", required=True)
    ap.add_argument("--engine", required=True)
    ap.add_argument("--base", required=True, help="the base binary")
    ap.add_argument("--cand", required=True, help="the candidate binary")
    ap.add_argument("--pairs", type=int, default=5)
    ap.add_argument("--labels", nargs=2, metavar=("BASE", "CAND"),
                    help="default: base-<session> and cand-<session>; labels must be new to the --out directory")
    ap.add_argument("--session", help="session id for the default labels (default: the start time)")
    ap.add_argument("--out", help="run.py --out (default: run.py's own)")
    args = ap.parse_args(argv)
    binary = {"base": args.base, "cand": args.cand}
    labels = args.labels or default_labels(args.session)
    label = {"base": labels[0], "cand": labels[1]}
    print("paired session: labels %s / %s" % labels, flush=True)
    failed = 0
    for r, arm in plan(args.pairs):
        cmd = [sys.executable, str(HERE / "run.py"), "--suite", args.suite, "--engine", args.engine,
               "--binary", binary[arm], "--label", label[arm], "--round", str(r)] + (["--out", args.out] if args.out else []) + rest
        print("round %d %s: %s" % (r, label[arm], " ".join(cmd[1:])), flush=True)
        rc = subprocess.call(cmd)
        if rc:
            failed += 1
            print("round %d %s: run.py exit %d (the report leaves this round out)" % (r, label[arm], rc), flush=True)
    print("paired session done: %d pairs, %d runs failed; report: tools/stress/report.py --paired %s %s --control <file> %s"
          % (args.pairs, failed, label["base"], label["cand"], args.out or ""))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
