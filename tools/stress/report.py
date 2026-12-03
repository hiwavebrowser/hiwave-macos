#!/usr/bin/env python3
"""Stress category report: median, min-max and N per suite, and A vs B.

    python3 tools/stress/report.py [RUNS_DIR ...]
    python3 tools/stress/report.py --compare develop candidate [RUNS_DIR ...]

Reads the run records run.py writes (default ~/zg-measure/stress-runs). Runs
are grouped by suite, engine and label (run.py --label; by default the first
8 of the binary's sha1). Partial runs (--only, --iterations) are left out
unless --partial is given, and are never mixed with full ones. Runs with the
live-turn watchdog raised (`live_turn_budget_ms` set, HIWAVE_STRESS_TURN_BUDGET_MS)
are likewise left out unless --raised-budget is given, and are never mixed
with default runs. A hiwave-headless run from before TOPLEVEL-CLOCK-REAL (its
record has no `timer_horizon_ms`: the engine's 5 s load horizon moved its
top-level page clock ahead of real time) is reported under its label with
" (pre-fix clock)" after it, so it is never compared with a later run. A run that started at a 1-minute load of 3 or more is
discarded (the `disc` column). A MotionMark ramp run whose lowest complexity
step ran below TARGET_FPS (58) is not a score either (the `<fps` column, and
"not at target fps" where no run is left to score): the ramp's fit around the
60 fps target has no knee to find (FRAME-FLOOR-HEADLESS).

--compare BASE CAND applies the landing rule to every suite and engine both
labels have scores for: the candidate regresses when its median is below the
base's median by more than max(FLOOR %, the base's own min-max spread %).
FLOOR defaults to 3 (--floor). Higher is better for all three suites. Exit
code 0 only when every suite either label has runs for was compared and
came out within noise or improved. Exit code 1 for any finding: a
regression, a base without a score, a candidate without one, a candidate
that failed any of its runs, or a different N on the two arms. Exit code 2
when nothing was compared at all (a mistyped label).

This report is its own: it is not part of the chrome board, RS1, WPT or the
parity campaign.
"""
import argparse
import json
import pathlib
import statistics
import sys

SCORE_LOAD = 3.0
# FRAME-FLOOR-HEADLESS: MotionMark's ramp score is the knee of a frame-time-vs-complexity fit around its
# 60 fps target. reporter.js sorts the ramp's samples by complexity and bins them (`frames[test].steps`),
# so steps[0] is the run's lowest-complexity samples: the points the fit starts from. When those are
# already below TARGET_FPS the fit has no at-target segment, its knee is ill-posed, and the score lands at
# either end (Multiply: 1 and 223 from the same binary). Such a run is not a score. (Inside a ramp those
# samples are mostly frames just after a big drop in complexity: on the Mac they average ~22 ms while a run
# held at complexity 1 takes 16.7 ms, so this reads the ramp, not a steady per-frame floor.)
TARGET_FPS = 58.0
# The label suffix of a hiwave-headless run from before TOPLEVEL-CLOCK-REAL (no `timer_horizon_ms`).
PRE_FIX = " (pre-fix clock)"
DEFAULT_DIR = pathlib.Path.home() / "zg-measure" / "stress-runs"


def load(dirs, partial, raised=False):
    runs = []
    for d in dirs:
        for f in sorted(pathlib.Path(d).glob("*.json")):
            try:
                r = json.loads(f.read_text())
            except ValueError:
                continue
            if r.get("schema") != 1 or bool(r.get("partial")) != partial:
                continue
            # A raised live-turn watchdog is a different engine setting: such a run is reported only on its
            # own, never beside or against default runs.
            if (r.get("live_turn_budget_ms") is not None) != raised:
                continue
            # TOPLEVEL-CLOCK-REAL: a headless run whose record has no `timer_horizon_ms` ran with the engine's
            # 5 s load horizon, and its top-level page clock jumped at the load. Its scores are reported
            # apart, under the label marked PRE_FIX, and never compared with runs taken after the fix.
            if r.get("engine") == "hiwave-headless" and "timer_horizon_ms" not in r:
                r["label"] = "%s%s" % (r.get("label"), PRE_FIX)
            r["_file"] = f.name
            # The Mac's load rule: a run that started at a 1-minute load of
            # SCORE_LOAD or more keeps its record but not its score.
            r["_valid"] = r["load_avg_before"][0] < SCORE_LOAD
            r["_below_target"] = below_target_fps(r)
            runs.append(r)
    return runs


def below_target_fps(r):
    """A MotionMark ramp run (no fixed `complexity`) whose lowest-complexity bin of samples, in any subtest,
    ran below TARGET_FPS (run.py's `frames`: reporter.js's samples sorted by complexity, in 12 bins)."""
    if r.get("suite") != "motionmark" or r.get("complexity") is not None:
        return False
    for test in (r.get("frames") or {}).values():
        steps = (test or {}).get("steps") or []
        if steps and isinstance(steps[0].get("fps"), (int, float)) and steps[0]["fps"] < TARGET_FPS:
            return True
    return False


def groups(runs):
    out = {}
    for r in runs:
        out.setdefault((r["suite"], r["engine"], r["label"]), []).append(r)
    return out


def summary(rs):
    discarded = len([r for r in rs if not r["_valid"]])
    rs = [r for r in rs if r["_valid"]]
    if not rs:
        return {"n": 0, "n_ok": 0, "not_ok": [], "shas": [], "pins": [], "wall_s": None, "load": None, "discarded": discarded,
                "not_at_target": 0}
    not_at_target = len([r for r in rs if r["_below_target"]])
    ok = [r["score"] for r in rs if r["status"] == "ok" and isinstance(r.get("score"), (int, float)) and not r["_below_target"]]
    s = {"discarded": discarded, "not_at_target": not_at_target, "n": len(rs), "n_ok": len(ok),
         "not_ok": sorted({r["status"] for r in rs if r["status"] != "ok"}),
         "shas": sorted({r["binary_sha1"][:10] for r in rs}), "pins": sorted({r["suite_sha"][:10] for r in rs}),
         "wall_s": round(statistics.median(r["wall_s"] for r in rs), 1),
         "load": round(max(r["load_avg_before"][0] for r in rs), 1)}
    if ok:
        med = statistics.median(ok)
        s.update(median=med, min=min(ok), max=max(ok), spread_pct=(max(ok) - min(ok)) / med * 100 if med else 0.0)
    return s


def fmt(v):
    return "-" if v is None else ("%.2f" % v if abs(v) < 1000 else "%.0f" % v)


def sub_medians(rs):
    """Median of each sub-score over the runs that have it."""
    vals = {}
    for r in rs:
        if r["status"] != "ok" or not r["_valid"]:
            continue
        for k, v in (r.get("sub_scores") or {}).items():
            if isinstance(v, (int, float)):
                vals.setdefault(k, []).append(v)
    return {k: statistics.median(v) for k, v in vals.items()}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("dirs", nargs="*", default=[str(DEFAULT_DIR)])
    ap.add_argument("--compare", nargs=2, metavar=("BASE", "CAND"), help="two run.py labels")
    ap.add_argument("--floor", type=float, default=3.0, help="regression floor, percent (default 3)")
    ap.add_argument("--partial", action="store_true", help="report the partial runs instead of the full ones")
    ap.add_argument("--raised-budget", action="store_true",
                    help="report the runs with the live-turn watchdog raised instead of the default ones")
    ap.add_argument("--subs", action="store_true", help="also print per-subtest medians")
    ap.add_argument("--json", action="store_true", help="print the summary as JSON")
    args = ap.parse_args()

    g = groups(load(args.dirs, args.partial, args.raised_budget))
    if not g:
        print("no %s%sruns under %s" % ("partial " if args.partial else "", "raised-budget " if args.raised_budget else "",
                                         ", ".join(args.dirs)))
        return 2
    table = {k: summary(v) for k, v in g.items()}

    if args.json and not args.compare:
        print(json.dumps([dict(suite=k[0], engine=k[1], label=k[2], **v) for k, v in sorted(table.items())], indent=1))
        return 0

    if not args.compare:
        print("%-12s %-16s %-14s %5s %10s %21s %8s %7s %5s %4s %6s  %s"
              % ("suite", "engine", "label", "N ok", "median", "min - max", "spread", "wall s", "load", "disc", "<fps", "not ok"))
        for (suite, engine, label), s in sorted(table.items()):
            rng = "%s - %s" % (fmt(s.get("min")), fmt(s.get("max"))) if "median" in s else "-"
            med = fmt(s.get("median")) if "median" in s or not s["not_at_target"] else "not at target fps"
            print("%-12s %-16s %-14s %2d/%-2d %10s %21s %7s%% %7s %5s %4d %6d  %s"
                  % (suite, engine, label[:14], s["n_ok"], s["n"], med, rng,
                     "%.1f" % s["spread_pct"] if "median" in s else "-", s["wall_s"], s["load"], s["discarded"],
                     s["not_at_target"], ",".join(s["not_ok"])))
            if args.subs:
                for name, v in sorted(sub_medians(g[(suite, engine, label)]).items()):
                    print("    %-48s %s" % (name, fmt(v)))
        print("disc = runs left out because they started at a 1-minute load of %.0f or more" % SCORE_LOAD)
        print("<fps = MotionMark ramp runs left out because their lowest complexity step ran below %.0f fps "
              "(the ramp's fit has no knee; not a score)" % TARGET_FPS)
        return 0

    base, cand = args.compare
    rows, bad = [], False
    empty = {"n": 0, "n_ok": 0, "not_ok": [], "discarded": 0, "not_at_target": 0}
    for suite, engine in sorted({(k[0], k[1]) for k in table if k[2] in (base, cand)}):
        b, c = table.get((suite, engine, base)) or empty, table.get((suite, engine, cand)) or empty
        row = {"suite": suite, "engine": engine, "base": b, "cand": c}
        # Every way a pair can fail to be a clean comparison is a finding:
        # only "within noise" and "improved" leave the exit code at 0.
        if b["not_at_target"] or c["not_at_target"]:
            row["verdict"] = "NOT AT TARGET FPS (base %d, candidate %d of their runs below %.0f fps at the lowest step)" % (
                b["not_at_target"], c["not_at_target"], TARGET_FPS)
        elif "median" not in b:
            row["verdict"] = "NO BASE SCORE (%d runs, %d discarded for load)" % (b["n"], b["discarded"])
        elif "median" not in c:
            row["verdict"] = "REGRESSION (base scored, candidate did not)"
        elif c["n_ok"] < c["n"]:
            row["verdict"] = "CANDIDATE FAILED %d OF %d RUNS (%s)" % (c["n"] - c["n_ok"], c["n"], ",".join(c["not_ok"]))
        elif b["n_ok"] != c["n_ok"]:
            row["verdict"] = "UNEQUAL N (base %d, candidate %d)" % (b["n_ok"], c["n_ok"])
        else:
            row["delta_pct"] = (c["median"] - b["median"]) / b["median"] * 100
            row["threshold_pct"] = max(args.floor, b["spread_pct"])
            if row["delta_pct"] < -row["threshold_pct"]:
                row["verdict"] = "REGRESSION"
            elif row["delta_pct"] > row["threshold_pct"]:
                row["verdict"] = "improved"
            else:
                row["verdict"] = "within noise"
        row["finding"] = row["verdict"] not in ("improved", "within noise")
        bad = bad or row["finding"]
        rows.append(row)
    if not rows:
        # A mistyped label compares nothing; nothing compared is not a pass.
        print("nothing to compare: no %sruns labelled %r or %r under %s (labels there: %s)"
              % ("partial " if args.partial else "", base, cand, ", ".join(args.dirs),
                 ", ".join(sorted({k[2] for k in table})) or "none"), file=sys.stderr)
        return 2
    if args.json:
        print(json.dumps(rows, indent=1))
        return 1 if bad else 0
    print("base = %s, candidate = %s; regression when the candidate's median is lower by more than "
          "max(%.1f%%, base min-max spread)" % (base, cand, args.floor))
    print("%-12s %-16s %16s %16s %8s %10s  %s" % ("suite", "engine", "base med (N)", "cand med (N)", "delta", "threshold", "verdict"))
    for r in rows:
        b, c = r["base"] or {}, r["cand"] or {}
        print("%-12s %-16s %11s (%d/%d) %11s (%d/%d) %8s %10s  %s"
              % (r["suite"], r["engine"], fmt(b.get("median")), b.get("n_ok", 0), b.get("n", 0),
                 fmt(c.get("median")), c.get("n_ok", 0), c.get("n", 0),
                 "%+.1f%%" % r["delta_pct"] if "delta_pct" in r else "-",
                 "%.1f%%" % r["threshold_pct"] if "threshold_pct" in r else "-", r["verdict"]))
        if args.subs and "delta_pct" in r:
            sb, sc = sub_medians(g[(r["suite"], r["engine"], base)]), sub_medians(g[(r["suite"], r["engine"], cand)])
            for name in sorted(set(sb) & set(sc)):
                if sb[name]:
                    print("    %-48s %10s %10s %+7.1f%%" % (name, fmt(sb[name]), fmt(sc[name]), (sc[name] - sb[name]) / sb[name] * 100))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
