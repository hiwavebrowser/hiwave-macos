#!/usr/bin/env python3
"""
diff.py: the first event where two FLIGHT-RECORDER dumps part.

    python3 tools/flight/diff.py A.jsonl B.jsonl [--context N]

A dump is what `parity-capture --flight-log` writes with HIWAVE_FLIGHT_RECORDER=1 (or
`rustkit_flight::Dump::to_jsonl`): one event per line, plus `{"dropped": n, "thread": t}` lines for
events a full ring let go. Two runs are compared thread by thread, threads aligned by name (an
unnamed thread's `ThreadId(n)` is just "unnamed", so a Mac run and a Linux run line up), each
thread's events in order. An event is compared on its kind, its two arguments, its detail and its
virtual time. Never on `seq` or wall time, and never on the duration an `*_end` event carries in
`b`: those differ between any two runs.

Prints the first divergence with the events before it, then the count of each kind in each run.
Exit 0 when the runs match, 1 when they part, 2 on bad input.
"""

import argparse
import json
import re
import sys
from collections import Counter

# Kinds whose `b` is a duration (wall time), not compared.
DURATION_KINDS = {"turn_end", "relayout_end"}


def thread_name(name):
    return "unnamed" if re.fullmatch(r"ThreadId\(\d+\)", name or "") else name


def load(path):
    """{thread: [event, ...]} in `seq` order; `dropped` lines are left out (see `load_dropped`)."""
    threads = {}
    with open(path) as f:
        rows = [json.loads(line) for line in f if line.strip()]
    for e in sorted((r for r in rows if "kind" in r), key=lambda r: r["seq"]):
        threads.setdefault(thread_name(e["thread"]), []).append(e)
    return threads


def load_dropped(path):
    with open(path) as f:
        rows = [json.loads(line) for line in f if line.strip()]
    return {thread_name(r["thread"]): r["dropped"] for r in rows if "dropped" in r}


def key(e):
    """What is compared: kind, arguments, detail and virtual time."""
    b = None if e["kind"] in DURATION_KINDS else e["b"]
    return (e["kind"], e["a"], b, e["detail"], e["virtual_us"])


def first_divergence(a, b):
    """(thread, index, event in A or None, event in B or None) for the first divergence, or None.

    Threads are taken in name order; within a thread the first index where the keys differ, or
    where one run's events end before the other's."""
    for thread in sorted(set(a) | set(b)):
        ea, eb = a.get(thread, []), b.get(thread, [])
        for i in range(max(len(ea), len(eb))):
            x = ea[i] if i < len(ea) else None
            y = eb[i] if i < len(eb) else None
            if x is None or y is None or key(x) != key(y):
                return thread, i, x, y
    return None


def show(e):
    if e is None:
        return "(no event: the run ended here)"
    virtual = "" if e["virtual_us"] < 0 else " @%.3f ms" % (e["virtual_us"] / 1000.0)
    detail = " [%s]" % e["detail"] if e["detail"] else ""
    return "%s a=%s b=%s%s%s" % (e["kind"], e["a"], e["b"], detail, virtual)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("a")
    parser.add_argument("b")
    parser.add_argument("--context", type=int, default=5, help="matching events shown before the divergence")
    args = parser.parse_args(argv)
    try:
        a, b = load(args.a), load(args.b)
        dropped = (load_dropped(args.a), load_dropped(args.b))
    except (OSError, ValueError, KeyError) as e:
        print("diff.py: %s" % e, file=sys.stderr)
        return 2
    for name, d in zip("AB", dropped):
        for thread, n in sorted(d.items()):
            print("note: run %s dropped %d events on %s (its ring was full): the start is missing" % (name, n, thread))
    found = first_divergence(a, b)
    if found is None:
        print("no divergence: %d threads, %d events" % (len(a), sum(len(v) for v in a.values())))
        rc = 0
    else:
        thread, index, x, y = found
        print("first divergence: thread %s, event #%d" % (thread, index))
        same = a.get(thread, [])[max(0, index - args.context):index]
        for e in same:
            print("    both  %s" % show(e))
        print("  A ->    %s" % show(x))
        print("  B ->    %s" % show(y))
        rc = 1
    ca = Counter(e["kind"] for v in a.values() for e in v)
    cb = Counter(e["kind"] for v in b.values() for e in v)
    changed = sorted(k for k in set(ca) | set(cb) if ca[k] != cb[k])
    if changed:
        print("counts that differ (A -> B):")
        for k in changed:
            print("    %-18s %d -> %d" % (k, ca[k], cb[k]))
    return rc


if __name__ == "__main__":
    sys.exit(main())
