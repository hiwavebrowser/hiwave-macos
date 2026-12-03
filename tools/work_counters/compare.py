#!/usr/bin/env python3
"""The counter gate, report-first (perf track P5): base vs candidate work counters.

Takes two counter sets written by run_set.py (the campaign cases, the 17 jsbench workloads and
frame churn, one process per input) from the SAME machine (`host.hw_id`, as tools/stress records
it; sets from two machines, or without a hw_id, are refused: exit 2). Prints, per input and per
counter, base, candidate and the change, then the flags:

  regression / improvement, by counter:
    bytecode_ops, gc_allocations, gc_allocated_bytes            beyond 0.5%
    gc_final_live_bytes, gc_peak_survivor_bytes                 beyond 5% AND 1 MB
    style_recalcs, elements_restyled, layout_passes,
    boxes_laid_out, display_lists, display_items                beyond 1%
  (`load_<counter>`, jsbench's load counters, takes its counter's rule; gc_collections and
  gc_survivor_bytes are reported, not flagged: they follow the threshold policy)
  gc_allocations and gc_allocated_bytes (and their load_ forms) are flagged at 0.5% but fail
  --strict only beyond +10% (gc_allocated_bytes also beyond +5% and 10 MB); smaller moves are
  report-only, ranked (allocation volume is a symptom; the acceptance replay's small real moves
  would have blocked a 41 MB fix, but churn that retains nothing shows only here)
  missing      an input, a counter or the peak RSS in one set only (or null on one side), or an
               input that did not run
  (and a warning when the same machine reports another OS or core count)
  rss          peak resident set 25% AND 64 MB above the base (report-only; RSS is not exact)

A counter that was 0 and grew is beyond any percentage. Report only: the exit code is 0 with
flags until the acceptance replay (#1532, #1544, #1558) shows the gate catches them with no false
flags base-vs-base; `--strict` (exit 1 on a blocking regression, or a missing input or counter)
is for after that. The acceptance replay passed on 2026-12-03 (gate store
runs/p4-acceptance-replay/); wiring --strict into the gate is the gate agent's step.

  python3 tools/work_counters/compare.py base.json cand.json [--json report.json] [--all] [--strict]
"""
import argparse
import json
import sys

MB = 1_000_000

# counter -> (percent, absolute floor in the counter's unit)
RULES = {}
for _c in ("bytecode_ops", "gc_allocations", "gc_allocated_bytes"):
    RULES[_c] = (0.5, 0)
# The allocation counters are flagged at their rule above (0.5%) but block under --strict only past
# these looser rules (any one): allocation volume is a symptom, and live and survivor bytes are
# what matter, but churn that retains nothing shows only here. The acceptance replay (2026-12-03)
# saw real but small gc_allocations moves (delta-blue +-1.46%, Air +0.82%) that would have
# blocked #1558, a fix that frees 41 MB.
STRICT_RULES = {
    "gc_allocations": [(10.0, 0)],
    "gc_allocated_bytes": [(10.0, 0), (5.0, 10 * MB)],
}
for _c in ("gc_final_live_bytes", "gc_peak_survivor_bytes"):
    RULES[_c] = (5.0, 1 * MB)
for _c in ("style_recalcs", "elements_restyled", "layout_passes", "boxes_laid_out", "display_lists",
           "display_items"):
    RULES[_c] = (1.0, 0)

RSS_PERCENT, RSS_FLOOR = 25.0, 64 * MB


class Refused(Exception):
    pass


def base_counter(counter):
    return counter[len("load_"):] if counter.startswith("load_") else counter


def rule_for(counter):
    return RULES.get(base_counter(counter))


def pct(base, cand):
    if base == 0:
        return 0.0 if cand == 0 else float("inf")
    return (cand - base) * 100.0 / base


def beyond(base, cand, percent, floor):
    """`cand` moved past the rule (up or down): more than `percent` and more than `floor`."""
    d = cand - base
    return abs(pct(base, cand)) > percent and abs(d) > floor


def check_hosts(base, cand):
    ids = [(d.get("host") or {}).get("hw_id") for d in (base, cand)]
    if None in ids:
        raise Refused("a counter set has no hw_id (run_set.py records tools/stress's hw_id); counters "
                      "are compared only between sets known to come from the same machine")
    if ids[0] != ids[1]:
        raise Refused("the sets are from two machines (hw_id %s, %s): counters are compared only on the "
                      "same machine" % tuple(ids))


def host_warnings(base, cand):
    """The same machine (hw_id) with another OS or CPU count: compared, with a warning."""
    bh, ch = base.get("host") or {}, cand.get("host") or {}
    return ["the machine's %s changed between the sets (%s -> %s)" % (k, bh.get(k), ch.get(k))
            for k in ("os", "cpus") if bh.get(k) != ch.get(k)]


def compare(base, cand):
    """Rows (every input and counter) and flags. Does not check the machine (check_hosts does)."""
    rows, flags = [], []
    bi, ci = base.get("inputs", {}), cand.get("inputs", {})
    for name in sorted(set(bi) | set(ci)):
        b, c = bi.get(name), ci.get(name)
        if b is None or c is None:
            flags.append({"input": name, "counter": "*", "kind": "missing", "blocking": True,
                          "detail": "only in the %s" % ("base" if c is None else "candidate")})
            continue
        if b.get("status") != "ok" or c.get("status") != "ok":
            flags.append({"input": name, "counter": "*", "kind": "missing", "blocking": True,
                          "detail": "status %s / %s" % (b.get("status"), c.get("status"))})
            continue
        bc, cc = b.get("counters") or {}, c.get("counters") or {}
        for k in sorted(set(bc) | set(cc)):
            # Absent and null are the same: no figure. On both sides, nothing to compare.
            bv, cv = bc.get(k), cc.get(k)
            if bv is None and cv is None:
                continue
            if bv is None or cv is None:
                flags.append({"input": name, "counter": k, "kind": "missing", "blocking": True,
                              "detail": "only in the %s" % ("base" if cv is None else "candidate")})
                continue
            row = {"input": name, "counter": k, "base": bc[k], "cand": cc[k], "pct": pct(bc[k], cc[k])}
            rows.append(row)
            rule = rule_for(k)
            if rule and beyond(bc[k], cc[k], *rule):
                strict = STRICT_RULES.get(base_counter(k))
                blocking = strict is None or any(beyond(bc[k], cc[k], *r) for r in strict)
                flags.append(dict(row, kind="regression" if cc[k] > bc[k] else "improvement",
                                  blocking=blocking))
        br, cr = b.get("peak_rss_bytes"), c.get("peak_rss_bytes")
        if (br is None) != (cr is None):
            flags.append({"input": name, "counter": "peak_rss_bytes", "kind": "missing", "blocking": False,
                          "detail": "only in the %s" % ("base" if cr is None else "candidate")})
        elif br and cr:
            row = {"input": name, "counter": "peak_rss_bytes", "base": br, "cand": cr, "pct": pct(br, cr)}
            rows.append(row)
            if cr - br > RSS_FLOOR and pct(br, cr) > RSS_PERCENT:
                flags.append(dict(row, kind="rss", blocking=False))
    return {"rows": rows, "flags": flags, "warnings": host_warnings(base, cand)}


def fmt_pct(p):
    return "new" if p == float("inf") else "%+.2f%%" % p


def render(report, base, cand, all_rows=False, strict=False):
    out = []
    host = base.get("host") or {}
    out.append("counter gate (%s): %s vs %s on hw_id %s (%s %s)" % (
        "--strict" if strict else "report only", base.get("label", "base"), cand.get("label", "candidate"), host.get("hw_id"), host.get("os", "?"),
        host.get("machine", "?")))
    moved = [r for r in report["rows"] if r["base"] != r["cand"]]
    shown = report["rows"] if all_rows else moved
    out.append("%d inputs, %d counters compared, %d moved" % (
        len({r["input"] for r in report["rows"]}), len(report["rows"]), len(moved)))
    if shown:
        out.append("%-44s %-26s %16s %16s %10s" % ("input", "counter", "base", "candidate", "change"))
        for r in shown:
            out.append("%-44s %-26s %16d %16d %10s" % (r["input"], r["counter"], r["base"], r["cand"],
                                                      fmt_pct(r["pct"])))
    for w in report.get("warnings", []):
        out.append("warning: " + w)
    flags = report["flags"]
    out.append("flags: %d" % len(flags) + ("" if flags else " (none)"))

    def line(f):
        if "base" in f:
            return "  %-11s %-44s %-26s %d -> %d (%s)" % (f["kind"], f["input"], f["counter"], f["base"],
                                                       f["cand"], fmt_pct(f["pct"]))
        return "  %-11s %-44s %-26s %s" % (f["kind"], f["input"], f["counter"], f["detail"])

    blocking = [f for f in flags if f["blocking"]]
    advisory = sorted((f for f in flags if not f["blocking"]), key=lambda f: -abs(f.get("pct", 0)))
    if blocking:
        out.append(" gated counters (a regression or a missing one fails --strict):")
        out.extend(line(f) for f in blocking)
    if advisory:
        out.append(" report-only (allocations under their --strict rule, peak RSS; largest first):")
        out.extend(line(f) for f in advisory)
    if strict:
        out.append("--strict: exit 1 on a gated regression or a missing input or counter")
    else:
        out.append("report only: the exit code does not depend on the flags (see the module docstring)")
    return "\n".join(out)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("base")
    ap.add_argument("cand")
    ap.add_argument("--json", help="also write the report here")
    ap.add_argument("--all", action="store_true", help="list every counter, not only those that moved")
    ap.add_argument("--strict", action="store_true",
                    help="exit 1 on a regression or a missing input (not yet accepted: see the docstring)")
    a = ap.parse_args(argv)
    with open(a.base) as f:
        base = json.load(f)
    with open(a.cand) as f:
        cand = json.load(f)
    try:
        check_hosts(base, cand)
    except Refused as e:
        print("refused: %s" % e, file=sys.stderr)
        return 2
    report = compare(base, cand)
    print(render(report, base, cand, a.all, a.strict))
    if a.json:
        with open(a.json, "w") as f:
            json.dump(report, f, indent=1, default=str)
    if a.strict and any(f["blocking"] and f["kind"] in ("regression", "missing") for f in report["flags"]):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
