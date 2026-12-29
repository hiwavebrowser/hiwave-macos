#!/usr/bin/env python3
"""sg-bench table: per-operation cost above the empty loop, and the ratio of one engine to another, from `bench.py` JSONL.

    python3 tools/sg-bench/table.py results.jsonl --turns 2000000 --base v8-interp boa

A micro workload runs `--turns` loop turns per iteration. The cost of an operation is (workload ms - empty_loop ms) / turns, in
ns; the ratio is the engine's cost over the base engine's. The last line of a result file for a (workload, engine) wins.
"""
import argparse
import json
import sys


def load(path):
    steady = {}
    for text in open(path):
        text = text.strip()
        if not text:
            continue
        r = json.loads(text)
        if "steady_ms" in r:
            steady[(r["workload"], r["engine"])] = r["steady_ms"]
        else:
            steady.pop((r["workload"], r["engine"]), None)
    return steady


def table(steady, engines, base, turns, empty="empty_loop"):
    """Rows of (workload, {engine: net ns}, {engine: ratio to base}); the empty loop is the floor."""
    floors = {e: steady.get((empty, e)) for e in engines}
    rows = []
    for w in sorted({w for (w, _) in steady} - {empty}):
        ns = {}
        for e in engines:
            t, f = steady.get((w, e)), floors[e]
            if t is not None and f is not None:
                ns[e] = (t - f) * 1e6 / turns
        ratios = {e: ns[e] / ns[base] for e in ns if base in ns and ns[base] > 0 and e != base}
        rows.append((w, ns, ratios))
    return rows


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("results")
    ap.add_argument("--turns", type=int, default=2_000_000)
    ap.add_argument("--base", required=True)
    ap.add_argument("engines", nargs="+")
    a = ap.parse_args(argv)
    steady = load(a.results)
    engines = [a.base] + [e for e in a.engines if e != a.base]
    print("| workload | " + " | ".join(f"{e} ns" for e in engines) + " | " + " | ".join(f"{e}/{a.base}" for e in engines[1:]) + " |")
    print("|---|" + "---|" * (len(engines) * 2 - 1))
    for w, ns, ratios in table(steady, engines, a.base, a.turns):
        cells = [f"{ns[e]:.1f}" if e in ns else "-" for e in engines] + [f"{ratios[e]:.1f}x" if e in ratios else "-" for e in engines[1:]]
        print(f"| {w} | " + " | ".join(cells) + " |")
    return 0


if __name__ == "__main__":
    sys.exit(main())
