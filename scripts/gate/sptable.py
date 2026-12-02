#!/usr/bin/env python3
"""The full Speedometer table for a batch's stress arms: every workload's median ms, base and head, and the change.

    python3 scripts/gate/sptable.py <stress dir> <base label> <head label> [--arm LABEL]... [--raised-budget]

Reads tools/stress/run.py records with tools/stress/report.py's own loader and filter, so the table and report.py
agree on which runs count: schema 1, full (not partial) runs, the default live-turn watchdog unless
--raised-budget, a run is scored only when it started under report.py's load limit and its status is ok. Runs are
grouped by the record's `label` field, as report.py groups them (a label never picks up a longer one).

Prints markdown: each arm's scored runs and median score (higher is better) with how many records it left out and
why, then one row per workload (median ms over the scored runs; change = arm / base - 1, negative is faster),
sorted faster first. A workload an arm has no value for reads "missing". Extra `--arm` labels (e.g. a
HIWAVE_GC_POLICY=upstream arm) get their own column. Pete's standing rule (2026-12-01): every batch result carries
this full table, not a watch list.
"""
from __future__ import annotations

import argparse
import statistics
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools" / "stress"))
import report  # noqa: E402


def arm_runs(d: Path, label: str, raised: bool = False) -> tuple[list[dict], dict]:
    """(the scored runs of `label`, {reason: count} of its records left out), by report.py's rules."""
    recs = [r for r in report.load([str(d)], partial=False, raised=raised)
            if r.get("suite") == "speedometer" and r.get("label") == label]
    left = {}
    scored = []
    for r in recs:
        if not r["_valid"]:
            left["load"] = left.get("load", 0) + 1
        elif r.get("status") != "ok" or not isinstance(r.get("score"), (int, float)):
            left[r.get("status") or "no score"] = left.get(r.get("status") or "no score", 0) + 1
        else:
            scored.append(r)
    return scored, left


def table(d: Path, base: str, head: str, arms: list[str] | tuple = (), raised: bool = False) -> str:
    labels = [base, head, *arms]
    runs, left = {}, {}
    for lab in labels:
        runs[lab], left[lab] = arm_runs(d, lab, raised)
        if not runs[lab]:
            raise SystemExit("no scored speedometer runs for label %s in %s (left out: %s)" % (lab, d, left[lab] or "none found"))
    sb = statistics.median(r["score"] for r in runs[base])
    out = []
    for lab in labels:
        s = statistics.median(r["score"] for r in runs[lab])
        why = ", ".join("%d %s" % (n, k) for k, n in sorted(left[lab].items()))
        out.append("- **%s**: %s, median %.4f%s%s" % (
            lab, " / ".join("%.4f" % r["score"] for r in runs[lab]), s,
            " (higher is better)" if lab == base else " (%+.2f%%, higher is better)" % ((s - sb) / sb * 100),
            "; left out: %s" % why if why else ""))
    subs = {lab: report.sub_medians(runs[lab]) for lab in labels}
    work = sorted(set().union(*(subs[lab].keys() for lab in labels)))
    cell = lambda v: "missing" if v is None else "%.0f" % v
    pct = lambda v, b: "-" if v is None or b is None else "%+.1f%%" % ((v / b - 1) * 100)
    hdr = "| workload | %s (ms) | %s (ms) | change |%s" % (base, head, "".join(" %s (ms) | vs base |" % a for a in arms))
    sep = "|---|---|---|---|" + "---|---|" * len(arms)
    rows = []
    for w in work:
        b, h = subs[base].get(w), subs[head].get(w)
        extra = "".join(" %s | %s |" % (cell(subs[a].get(w)), pct(subs[a].get(w), b)) for a in arms)
        key = (h / b - 1) if (b and h is not None) else float("inf")
        rows.append((key, w, "| %s | %s | %s | %s |%s" % (w, cell(b), cell(h), pct(h, b), extra)))
    out += ["", hdr, sep] + [r for _, _, r in sorted(rows)]
    out.append("\n(median ms over each arm's scored runs; change = arm / base - 1, negative is faster)")
    return "\n".join(out)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("dir")
    ap.add_argument("base")
    ap.add_argument("head")
    ap.add_argument("--arm", action="append", default=[])
    ap.add_argument("--raised-budget", action="store_true", help="the raised live-turn watchdog runs, as report.py")
    a = ap.parse_args(argv)
    print(table(Path(a.dir), a.base, a.head, a.arm, a.raised_budget))
    return 0


if __name__ == "__main__":
    sys.exit(main())
