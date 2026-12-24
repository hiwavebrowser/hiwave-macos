#!/usr/bin/env python3
"""How long until every running lane job should have ended, by how long jobs of the same kind took before.

    lane_time.py [QUEUE_DIR/lanes]     prints whole seconds (0: none runs), or "unknown: <job>: <why>"

A kind is the job's name with its numbers and commit hashes blanked (cssv-8 and cssv-7 are one kind, smk-pr2283-92abdf27 and
smk-pr2172-9f0bf3b9 another). A job is given the longest of its kind's last KEEP runs. A job of a new kind, or one that has
already run longer than that, is "unknown": the caller (gate_busy.sh, gate_timed_begin) must not count on it ending.
"""
import os
import re
import sys
import time
from pathlib import Path

KEEP = 5
LINE = re.compile(r"^\[(\d{4}-\d\d-\d\d \d\d:\d\d:\d\d)\] (run|done) (\S+) slot \d+")


def kind(name: str) -> str:
    return re.sub(r"\d+", "#", re.sub(r"(?<![0-9a-zA-Z])[0-9a-f]{8,40}(?![0-9a-zA-Z])", "#", name))


def past(log: str) -> dict:
    """kind -> the seconds its last KEEP finished runs took."""
    began, took = {}, {}
    for line in log.splitlines():
        m = LINE.match(line)
        if not m:
            continue
        at, what, name = time.mktime(time.strptime(m[1], "%Y-%m-%d %H:%M:%S")), m[2], m[3]
        if what == "run":
            began[name] = at
        elif name in began:
            took.setdefault(kind(name), []).append(at - began.pop(name))
    return {k: v[-KEEP:] for k, v in took.items()}


def left(lanes: Path, now: float) -> tuple[int, str]:
    """(seconds, ""), or (0, why) when a running job's end cannot be told."""
    runs, most = past((lanes / "lanes.log").read_text(errors="replace")), 0
    for pid in sorted((lanes / "running").glob("*.pid")):
        try:
            age = now - pid.stat().st_mtime
        except FileNotFoundError:   # it ended just now
            continue
        known = runs.get(kind(pid.stem))
        if not known:
            return 0, "%s: no earlier run of its kind" % pid.stem
        if age > max(known):
            return 0, "%s: runs for %d s, the longest before took %d s" % (pid.stem, age, max(known))
        most = max(most, int(max(known) - age))
    return most, ""


if __name__ == "__main__":
    state = os.environ.get("GATE_STATE_DIR") or str(Path.home() / "repos/gate-state")
    queue = os.environ.get("GATE_QUEUE_DIR") or state + "/queue"
    s, why = left(Path(sys.argv[1] if len(sys.argv) > 1 else queue + "/lanes"), time.time())
    print("unknown: " + why if why else s)
