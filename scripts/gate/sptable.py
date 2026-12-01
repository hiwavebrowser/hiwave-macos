#!/usr/bin/env python3
"""The full Speedometer table for a batch's stress arms: every workload's median ms, base and head, and the change.

    python3 scripts/gate/sptable.py <stress dir> <base label> <head label> [--arm LABEL]...

Reads tools/stress/run.py records (speedometer_*_<label>_*.json) and prints markdown: a score line (runs and
medians), then one row per workload, sorted by change (faster first). Extra `--arm` labels (e.g. a
HIWAVE_GC_POLICY=upstream arm) get their own median column and change against base. Pete's standing rule
(2026-12-01): every batch result carries this full table, not a watch list.
"""
from __future__ import annotations

import argparse
import glob
import json
import statistics
import sys
from pathlib import Path


def load(d: Path, label: str) -> list[dict]:
    return [json.loads(Path(f).read_text()) for f in sorted(glob.glob(str(d / ("speedometer_*_%s_*.json" % label))))]


def table(d: Path, base: str, head: str, arms: list[str] = ()) -> str:
    recs = {lab: load(d, lab) for lab in (base, head, *arms)}
    for lab, rs in recs.items():
        if not rs:
            raise SystemExit("no speedometer records for label %s in %s" % (lab, d))
    med = lambda rs, w: statistics.median([r["sub_scores"][w] for r in rs if (r.get("sub_scores") or {}).get(w)])
    score = lambda rs: statistics.median([r["score"] for r in rs if r.get("score")])
    out = []
    sb = score(recs[base])
    for lab, rs in recs.items():
        s = score(rs)
        out.append("- **%s**: %s, median %.4f%s" % (lab, " / ".join("%.4f" % r["score"] for r in rs if r.get("score")), s,
                                                  "" if lab == base else " (%+.2f%%)" % ((s - sb) / sb * 100)))
    work = sorted({w for r in recs[base] for w in (r.get("sub_scores") or {})})
    hdr = "| workload | %s (ms) | %s (ms) | change |%s" % (base, head, "".join(" %s (ms) | vs base |" % a for a in arms))
    sep = "|---|---|---|---|" + "---|---|" * len(arms)
    rows = []
    for w in work:
        b, h = med(recs[base], w), med(recs[head], w)
        extra = "".join(" %.0f | %+.1f%% |" % (med(recs[a], w), (med(recs[a], w) / b - 1) * 100) for a in arms)
        rows.append(((h / b - 1), "| %s | %.0f | %.0f | %+.1f%% |%s" % (w, b, h, (h / b - 1) * 100, extra)))
    out += ["", hdr, sep] + [r for _, r in sorted(rows)]
    out.append("\n(median ms of each arm's runs; change = head / base - 1; negative is faster)")
    return "\n".join(out)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("dir")
    ap.add_argument("base")
    ap.add_argument("head")
    ap.add_argument("--arm", action="append", default=[])
    a = ap.parse_args(argv)
    print(table(Path(a.dir), a.base, a.head, a.arm))
    return 0


if __name__ == "__main__":
    sys.exit(main())
