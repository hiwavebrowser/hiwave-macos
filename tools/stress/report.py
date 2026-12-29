#!/usr/bin/env python3
"""Stress category report: median, min-max and N per suite, and A vs B.

    python3 tools/stress/report.py [RUNS_DIR ...]
    python3 tools/stress/report.py --compare develop candidate [RUNS_DIR ...]

Reads the run records run.py writes (default stress-runs beside $STRESS_SUITES). Runs
are grouped by suite, engine and label (run.py --label; by default the first
8 of the binary's sha1). Partial runs (--only, --iterations) are left out
unless --partial is given, and are never mixed with full ones. Runs with the
live-turn watchdog raised (`live_turn_budget_ms` set, HIWAVE_STRESS_TURN_BUDGET_MS)
are likewise left out unless --raised-budget is given, and are never mixed
with default runs. A HiWave run (hiwave-headless or the app) from before
TOPLEVEL-CLOCK-REAL (its record has no `timer_horizon_ms`: the engine's 5 s
load horizon moved its top-level page clock ahead of real time; app records
carry the field from the CLOCK-FOLLOWUP change on, so an app run taken
between #1637 and it is labelled pre-fix too) is reported under its label with
" (pre-fix clock)" after it, so it is never compared with a later run. A run that started at a 1-minute load of 3 or more, or
that a CI job ran beside (its `ci_overlap`, from the runners' own job records:
ci_windows.py), is discarded (the `disc` column), and so is one whose CI check was not made (`ci_overlap` null;
also counted in `ci?`; a record from before the field is scored as before). A MotionMark ramp run whose lowest complexity
step ran below TARGET_FPS (58) is not a score either (the `<fps` column, and
"not at target fps" where no run is left to score): the ramp's fit around the
60 fps target has no knee to find (FRAME-FLOOR-HEADLESS). Nor is a MotionMark run that drew in another frame size than
expected, or whose size was not read (its record's `not_comparable`, run.py): it did another amount of work.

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
import os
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
# The label suffix of a HiWave run (headless or the app) from before TOPLEVEL-CLOCK-REAL (no `timer_horizon_ms`).
PRE_FIX = " (pre-fix clock)"
DEFAULT_DIR = pathlib.Path(os.environ["STRESS_SUITES"]).parent / "stress-runs" if os.environ.get("STRESS_SUITES") else None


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
            # TOPLEVEL-CLOCK-REAL: a HiWave run (headless or the app) whose record has no `timer_horizon_ms`
            # ran with the engine's 5 s load horizon, and its top-level page clock jumped at the load. The summary and --compare
            # report it apart, under its label marked PRE_FIX (`groups`), never against runs taken after the
            # fix. A paired session keeps the label as recorded, so one taken before the fix still pairs
            # within itself; `mixed` refuses arms from both sides of the fix.
            r["_pre_fix"] = r.get("engine") in ("hiwave-headless", "hiwave") and "timer_horizon_ms" not in r
            r["_file"] = f.name
            # The Mac's load rule: a run that started at a 1-minute load of
            # SCORE_LOAD or more keeps its record but not its score.
            r["_valid"] = r["load_avg_before"][0] < SCORE_LOAD
            # CI-OVERLAP-DETECT: nor does a run a CI job ran beside (run.py's `ci_overlap`, from the runners'
            # own job records).
            r["_ci"] = bool(r.get("ci_overlap"))
            # A record that has the field with null: the runners' records were not read, so nothing says no CI job
            # ran beside it; not scored either, counted apart (`ci?`). A record from before the field is scored as before.
            r["_ci_unchecked"] = "ci_overlap" in r and r["ci_overlap"] is None
            r["_valid"] = r["_valid"] and not r["_ci"] and not r["_ci_unchecked"]
            r["_below_target"] = below_target_fps(r)
            r["_other_frame"] = bool(r.get("not_comparable"))   # a record from before the field is scored as before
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
        label = r["label"] + PRE_FIX if r["_pre_fix"] else r["label"]
        out.setdefault((r["suite"], r["engine"], label), []).append(r)
    return out


def summary(rs):
    discarded = len([r for r in rs if not r["_valid"]])
    # Of those, the runs whose CI check was not made (`ci?`): not scored, and not mistaken for clean ones either.
    unchecked = len([r for r in rs if r.get("_ci_unchecked")])
    rs = [r for r in rs if r["_valid"]]
    if not rs:
        return {"n": 0, "n_ok": 0, "not_ok": [], "shas": [], "pins": [], "wall_s": None, "load": None, "discarded": discarded,
                "ci_unchecked": unchecked, "not_at_target": 0, "other_frame": 0}
    not_at_target = len([r for r in rs if r["_below_target"]])
    ok = [r["score"] for r in rs if scored(r)]
    s = {"discarded": discarded, "ci_unchecked": unchecked, "not_at_target": not_at_target,
         "other_frame": len([r for r in rs if r["_other_frame"]]), "n": len(rs), "n_ok": len(ok),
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
        if r["status"] != "ok" or not r["_valid"] or r["_other_frame"]:
            continue
        for k, v in (r.get("sub_scores") or {}).items():
            if isinstance(v, (int, float)):
                vals.setdefault(k, []).append(v)
    return {k: statistics.median(v) for k, v in vals.items()}


# ------------------------------------------------------------------ paired sessions (perf-measurement track, Step 4)
#
# A paired session (paired.py) runs base and candidate back to back in each round, alternating which goes first.
# --paired judges it on the per-round paired difference, cand / base - 1, not on two medians: the machine's drift
# within a session moves both runs of a round together and cancels. The score regresses when the median paired
# difference is below -max(PAIRED_FLOOR, the control's own score range); a workload (sub-score) is a mover only when
# its median paired difference lies outside the range a base-vs-base control saw for it on the same machine.
# Without a control, no workload is called a mover. (2026-12-02 control on Aftermath, Speedometer, 10 rounds of one
# binary: score paired range -0.45..+0.47%; workloads mostly within +-1.5%, Angular and ES6-Webpack +-6..8%.)

PAIRED_FLOOR = 1.0
MIN_PAIRS = 3


def scored(r):
    return r["_valid"] and r.get("status") == "ok" and isinstance(r.get("score"), (int, float)) and \
        not r["_below_target"] and not r["_other_frame"]


def pair_up(base_runs, cand_runs):
    """([(base, cand)] in round order, [why a round was left out]). Pairs by the records' `round` when every run has
    one, else by start order (the n-th base run with the n-th candidate run)."""
    if base_runs + cand_runs and all(r.get("round") is not None for r in base_runs + cand_runs):
        b = {r["round"]: r for r in base_runs}
        c = {r["round"]: r for r in cand_runs}
        pairs, dropped = [], []
        for k in sorted(set(b) | set(c)):
            if k in b and k in c:
                pairs.append((b[k], c[k]))
            else:
                dropped.append("round %d: left out (no %s run)" % (k, "candidate" if k in b else "base"))
        return pairs, dropped
    b = sorted(base_runs, key=lambda r: r.get("started") or "")
    c = sorted(cand_runs, key=lambda r: r.get("started") or "")
    n = min(len(b), len(c))
    dropped = ["run %d of %s: left out (no %s run to pair it with)" % (i + 1, "base" if len(b) > n else "candidate",
                                                                       "candidate" if len(b) > n else "base")
               for i in range(n, max(len(b), len(c)))]
    return list(zip(b[:n], c[:n])), dropped


def item_value(r, item):
    v = r.get("score") if item is None else (r.get("sub_scores") or {}).get(item)
    return v if isinstance(v, (int, float)) and not isinstance(v, bool) else None


def paired_pct(pairs, item):
    """cand / base - 1 in percent per pair, for the score (item None) or one sub-score."""
    out = []
    for b, c in pairs:
        x, y = item_value(b, item), item_value(c, item)
        if x is not None and y is not None and x:
            out.append((y / x - 1) * 100)
    return out


def items_of(pairs):
    names = set()
    for b, c in pairs:
        names |= set((b.get("sub_scores") or {})) & set((c.get("sub_scores") or {}))
    return sorted(names)


def session_runs(args, a, b):
    """{(suite, engine): (scored runs of a, scored runs of b, [left out], every run of a, every run of b)}."""
    runs = load(args.dirs, args.partial, args.raised_budget)
    out = {}
    for r in runs:
        if r["label"] not in (a, b):
            continue
        k = (r["suite"], r["engine"])
        out.setdefault(k, ([], [], [], [], []))
        out[k][3 if r["label"] == a else 4].append(r)
        if not scored(r):
            out[k][2].append("%s: not scored (%s)" % (r["_file"], ("ci overlap" if r["_ci"] else "ci not checked" if r["_ci_unchecked"] else "load") if not r["_valid"]
                                                       else r["not_comparable"] if r["_other_frame"] else r.get("status")))
            continue
        out[k][0 if r["label"] == a else 1].append(r)
    return out


def mixed(all_a, all_b):
    """Why these runs are not one session, or []: a (label, round) recorded twice (one would silently replace the
    other), an arm run with more than one binary, runs from more than one machine, or runs from both sides of
    TOPLEVEL-CLOCK-REAL (a HiWave record without `timer_horizon_ms` beside one with it)."""
    out = []
    eras = {r["_pre_fix"] for r in all_a + all_b}
    if len(eras) > 1:
        before = sorted(r["_file"] for r in all_a + all_b if r["_pre_fix"])
        out.append("runs from before and after TOPLEVEL-CLOCK-REAL (%d without timer_horizon_ms: %s): their page "
                   "clocks differ" % (len(before), ", ".join(before[:3]) + (", ..." if len(before) > 3 else "")))
    for arm in (all_a, all_b):
        seen = {}
        for r in arm:
            if r.get("round") is not None:
                seen.setdefault(r["round"], []).append(r["_file"])
        out += ["%s round %d recorded twice (%s): runs from two sessions under one label" % (
            arm[0]["label"], k, ", ".join(sorted(f))) for k, f in sorted(seen.items()) if len(f) > 1]
        shas = sorted({r.get("binary_sha1") or "(none recorded)" for r in arm})
        if len(shas) > 1:
            out.append("%s ran %d binaries (%s): one arm is one binary" % (arm[0]["label"], len(shas),
                                                                            ", ".join(str(x)[:10] for x in shas)))
    ids = {(r.get("host") or {}).get("hw_id") for r in all_a + all_b} - {None}
    if len(ids) > 1:
        out.append("runs from %d machines (hw_id %s)" % (len(ids), ", ".join(sorted(ids))))
    return out


def host_match(ctl_host, runs):
    """(refusal or None, [warnings]) for holding these runs to a control made on ctl_host."""
    ctl_host = ctl_host or {}
    hosts = [r.get("host") or {} for r in runs]
    ids = {h.get("hw_id") for h in hosts}
    warnings = []
    if ctl_host.get("hw_id") and None not in ids:
        if ids != {ctl_host["hw_id"]}:
            return "the control is from another machine (hw_id %s; this session %s): its ranges do not apply" % (
                ctl_host["hw_id"], ", ".join(sorted(ids))), warnings
    else:
        model = {(h.get("cpus"), h.get("machine")) for h in hosts}
        if model != {(ctl_host.get("cpus"), ctl_host.get("machine"))}:
            return "the control is from another machine (%s cpus %s; this session %s): its ranges do not apply" % (
                ctl_host.get("cpus"), ctl_host.get("machine"), ", ".join("%s cpus %s" % m for m in sorted(model, key=str))), warnings
        warnings.append("no hardware id on the %s: matched on the model only (%s cpus, %s)" % (
            "control" if not ctl_host.get("hw_id") else "session's records", ctl_host.get("cpus"), ctl_host.get("machine")))
    oses = {h.get("os") for h in hosts}
    if oses != {ctl_host.get("os")}:
        warnings.append("OS changed since the control: control %s, this session %s; remake the control if the "
                        "ranges look off" % (ctl_host.get("os"), ", ".join(sorted(map(str, oses)))))
    return None, warnings


def make_control(args):
    a, b = args.make_control
    out = []
    problems = []
    for (suite, engine), (ra, rb, left, all_a, all_b) in sorted(session_runs(args, a, b).items()):
        why = mixed(all_a, all_b)
        if why:
            problems += ["%s %s: %s" % (suite, engine, w) for w in why]
            continue
        pairs, dropped = pair_up(ra, rb)
        items = {}
        for name in [None] + items_of(pairs):
            d = paired_pct(pairs, name)
            if d:
                items["score" if name is None else name] = {"min": round(min(d), 3), "max": round(max(d), 3),
                                                            "median": round(statistics.median(d), 3), "n": len(d)}
        first = (ra or rb or [{}])[0]
        host = dict(first.get("host") or {})
        bad = sorted({(r.get("host") or {}).get("hw_id_problem") for r in all_a + all_b} - {None})
        if bad:
            problems.append("%s %s: runs recorded hw_id problems (%s); fix the salt and run the control again"
                            % (suite, engine, "; ".join(bad)))
            continue
        if args.hardware_id and not host.get("hw_id"):
            host["hw_id"], host["hw_id_source"] = args.hardware_id, "given to --make-control (the records predate hw_id)"
        if not host.get("hw_id"):
            problems.append("%s %s: the runs have no hw_id (give --hardware-id only for records that predate the "
                            "field)" % (suite, engine))
            continue
        host = {k: host[k] for k in ("cpus", "machine", "os", "hw_id", "hw_id_source") if k in host}
        out.append({"schema": 1, "kind": "base-vs-base control", "suite": suite, "engine": engine, "labels": [a, b],
                    "pairs": len(pairs), "dropped": dropped + left, "host_name": args.host_name,
                    "host": host, "binary_sha1": sorted({r.get("binary_sha1") or "(none recorded)" for r in ra + rb}),
                    "suite_sha": first.get("suite_sha"), "made_from": sorted({r.get("started", "")[:10] for r in ra + rb}),
                    # TOPLEVEL-CLOCK-REAL: "pre-fix" when its runs had the engine's 5 s load horizon.
                    "clock": "pre-fix" if any(r["_pre_fix"] for r in ra + rb) else "real",
                    "items": items})
    if problems:
        print("no control written:\n  " + "\n  ".join(problems), file=sys.stderr)
        return 1
    if not out:
        print("nothing to make a control from: no scored runs labelled %r or %r" % (a, b), file=sys.stderr)
        return 2
    doc = out[0] if len(out) == 1 else out
    text = json.dumps(doc, indent=1) + "\n"
    if args.control_out:
        pathlib.Path(args.control_out).write_text(text)
        print("control written: %s (%s)" % (args.control_out, ", ".join("%s %s, %d pairs" % (c["suite"], c["engine"], c["pairs"]) for c in out)))
    else:
        print(text, end="")
    return 0


def load_controls(path):
    if not path:
        return {}
    doc = json.loads(pathlib.Path(path).read_text())
    return {(c["suite"], c["engine"]): c for c in (doc if isinstance(doc, list) else [doc])}


def paired_main(args):
    if args.make_control:
        return make_control(args)
    base, cand = args.paired
    floor = PAIRED_FLOOR if args.floor is None else args.floor
    controls = load_controls(args.control)
    rows, bad = [], False
    for (suite, engine), (rb, rc, left, all_b, all_c) in sorted(session_runs(args, base, cand).items()):
        why = mixed(all_b, all_c)
        pairs, dropped = ([], []) if why else pair_up(rb, rc)
        ctl = controls.get((suite, engine))
        row = {"suite": suite, "engine": engine, "pairs": len(pairs), "left_out": dropped + left, "movers": [], "items": {},
               "warnings": [], "mixed": why}
        if ctl and not why:
            refusal, row["warnings"] = host_match(ctl.get("host"), all_b + all_c)
            if refusal:
                row["control_problem"] = refusal
                ctl = None
            else:
                # A control without "clock" predates the field, so its runs predate TOPLEVEL-CLOCK-REAL too.
                ctl_pre = ctl.get("clock", "pre-fix") == "pre-fix"
                session_pre = any(r["_pre_fix"] for r in all_b + all_c)
                if ctl_pre != session_pre:
                    row["warnings"].append(
                        "the control's runs are %s TOPLEVEL-CLOCK-REAL and this session's %s: its ranges are a "
                        "noise estimate from the other clock; remake it with --make-control" % (
                            "from before" if ctl_pre else "from after", "from before" if session_pre else "from after"))
        for name in [None] + items_of(pairs):
            d = paired_pct(pairs, name)
            if not d:
                continue
            key = "score" if name is None else name
            it = {"median_pct": round(statistics.median(d), 3), "min_pct": round(min(d), 3), "max_pct": round(max(d), 3),
                  "base_median": statistics.median(item_value(b, name) for b, _ in pairs if item_value(b, name) is not None),
                  "cand_median": statistics.median(item_value(c, name) for _, c in pairs if item_value(c, name) is not None)}
            c = (ctl or {}).get("items", {}).get(key)
            if c:
                it["control"] = [round(c["min"], 2), round(c["max"], 2)]
            row["items"][key] = it
            if name is not None and c and not (c["min"] <= it["median_pct"] <= c["max"]):
                row["movers"].append({"item": key, "median_pct": it["median_pct"], "range_pct": [it["min_pct"], it["max_pct"]],
                                      "control": it["control"]})
        row["mover_rule"] = ("outside the control's per-round range (%s, %d pairs, %s)" % (
            ctl.get("host_name") or "?", ctl["pairs"], ", ".join(ctl.get("made_from") or [])) if ctl else
            "no control: no workload is called a mover (make one with --make-control from a base-vs-base session "
            "on this machine)")
        ctl_score = (ctl or {}).get("items", {}).get("score")
        row["threshold_pct"] = round(max(floor, max(abs(ctl_score["min"]), abs(ctl_score["max"])) if ctl_score else 0.0), 2)
        sc = row["items"].get("score")
        if why:
            row["verdict"] = "NOT ONE SESSION"
        elif row.get("control_problem"):
            row["verdict"] = "CONTROL FROM ANOTHER MACHINE"
        elif len(pairs) < MIN_PAIRS or sc is None:
            row["verdict"] = "TOO FEW PAIRS (%d; at least %d)" % (len(pairs), MIN_PAIRS)
        elif sc["median_pct"] < -row["threshold_pct"]:
            row["verdict"] = "REGRESSION"
        elif sc["median_pct"] > row["threshold_pct"]:
            row["verdict"] = "improved"
        else:
            row["verdict"] = "within noise"
        row["finding"] = row["verdict"] not in ("improved", "within noise")
        bad = bad or row["finding"]
        rows.append(row)
    if not rows:
        print("nothing to compare: no scored runs labelled %r or %r under %s" % (base, cand, ", ".join(args.dirs)), file=sys.stderr)
        return 2
    if args.json:
        print(json.dumps(rows, indent=1))
        return 1 if bad else 0
    print("paired: base = %s, candidate = %s; change = candidate / base - 1 per round (for Speedometer workloads, ms: "
          "negative is faster). Score regression below -max(%.1f%%, the control's score range)." % (base, cand, floor))
    for row in rows:
        sc = row["items"].get("score", {})
        print("\n%s %s: %d pairs; score median %s (per round %s..%s), threshold %.2f%%: %s" % (
            row["suite"], row["engine"], row["pairs"], "%+.2f%%" % sc["median_pct"] if sc else "-",
            "%+.2f" % sc["min_pct"] if sc else "-", "%+.2f%%" % sc["max_pct"] if sc else "-", row["threshold_pct"], row["verdict"]))
        for w in row["mixed"]:
            print("  NOT ONE SESSION: " + w)
        if row.get("control_problem"):
            print("  " + row["control_problem"])
        for w in row["warnings"]:
            print("  warning: " + w)
        for why in row["left_out"]:
            print("  " + why)
        print("  movers: %s" % (", ".join("%s %+.2f%% (control %+.2f..%+.2f%%)" % (m["item"], m["median_pct"], m["control"][0], m["control"][1])
                                         for m in row["movers"]) or "none") + "; rule: " + row["mover_rule"])
        print("  %-44s %10s %10s %9s %17s %17s  %s" % ("item", "base med", "cand med", "paired", "per round", "control", "call"))
        for key, it in sorted(row["items"].items(), key=lambda kv: (kv[0] != "score", kv[0])):
            ctl = it.get("control")
            call = ("score: " + row["verdict"]) if key == "score" else (
                "MOVER" if any(m["item"] == key for m in row["movers"]) else ("in control range" if ctl else "-"))
            print("  %-44s %10s %10s %+8.2f%% %8.2f..%+.2f%% %17s  %s" % (
                key[:44], fmt(it["base_median"]), fmt(it["cand_median"]), it["median_pct"], it["min_pct"], it["max_pct"],
                "%+.2f..%+.2f%%" % tuple(ctl) if ctl else "-", call))
    return 1 if bad else 0


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("dirs", nargs="*" if DEFAULT_DIR else "+", default=[str(DEFAULT_DIR)] if DEFAULT_DIR else None)
    ap.add_argument("--compare", nargs=2, metavar=("BASE", "CAND"), help="two run.py labels")
    ap.add_argument("--floor", type=float, help="regression floor, percent (default 3 with --compare, %.0f with --paired)"
                    % PAIRED_FLOOR)
    ap.add_argument("--paired", nargs=2, metavar=("BASE", "CAND"),
                    help="judge a paired session (paired.py): per-round paired difference, movers against --control")
    ap.add_argument("--control", help="a base-vs-base control file (--make-control) for --paired")
    ap.add_argument("--make-control", nargs=2, metavar=("A", "B"),
                    help="write a control from a base-vs-base session (one binary under labels A and B)")
    ap.add_argument("--control-out", help="where --make-control writes")
    ap.add_argument("--host-name", help="--make-control: the machine's name, for the reader (e.g. aftermath)")
    ap.add_argument("--hardware-id", help="--make-control: the machine's hw_id (run.py's host_info) when the records "
                                          "predate it; recorded as given")
    ap.add_argument("--partial", action="store_true", help="report the partial runs instead of the full ones")
    ap.add_argument("--raised-budget", action="store_true",
                    help="report the runs with the live-turn watchdog raised instead of the default ones")
    ap.add_argument("--subs", action="store_true", help="also print per-subtest medians")
    ap.add_argument("--json", action="store_true", help="print the summary as JSON")
    args = ap.parse_args()
    if args.paired or args.make_control:
        return paired_main(args)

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
        print("%-12s %-16s %-14s %5s %10s %21s %8s %7s %5s %4s %3s %6s  %s"
              % ("suite", "engine", "label", "N ok", "median", "min - max", "spread", "wall s", "load", "disc", "ci?", "<fps", "not ok"))
        for (suite, engine, label), s in sorted(table.items()):
            rng = "%s - %s" % (fmt(s.get("min")), fmt(s.get("max"))) if "median" in s else "-"
            med = fmt(s.get("median")) if "median" in s else "other frame size" if s["other_frame"] else \
                "not at target fps" if s["not_at_target"] else "-"
            print("%-12s %-16s %-14s %2d/%-2d %10s %21s %7s%% %7s %5s %4d %3d %6d  %s"
                  % (suite, engine, label[:14], s["n_ok"], s["n"], med, rng,
                     "%.1f" % s["spread_pct"] if "median" in s else "-", s["wall_s"], s["load"], s["discarded"],
                     s["ci_unchecked"], s["not_at_target"], ",".join(s["not_ok"])))
            if args.subs:
                for name, v in sorted(sub_medians(g[(suite, engine, label)]).items()):
                    print("    %-48s %s" % (name, fmt(v)))
        print("disc = runs left out because they started at a 1-minute load of %.0f or more, a CI job ran beside them, "
              "or their CI check was not made (ci? = how many of those last)" % SCORE_LOAD)
        print("<fps = MotionMark ramp runs left out because their lowest complexity step ran below %.0f fps "
              "(the ramp's fit has no knee; not a score)" % TARGET_FPS)
        return 0

    base, cand = args.compare
    rows, bad = [], False
    empty = {"n": 0, "n_ok": 0, "not_ok": [], "discarded": 0, "ci_unchecked": 0, "not_at_target": 0, "other_frame": 0}
    for suite, engine in sorted({(k[0], k[1]) for k in table if k[2] in (base, cand)}):
        b, c = table.get((suite, engine, base)) or empty, table.get((suite, engine, cand)) or empty
        row = {"suite": suite, "engine": engine, "base": b, "cand": c}
        # Every way a pair can fail to be a clean comparison is a finding:
        # only "within noise" and "improved" leave the exit code at 0.
        if b["other_frame"] or c["other_frame"]:
            row["verdict"] = "NOT COMPARABLE (base %d, candidate %d of their runs drew in another frame size, or it was not read)" % (
                b["other_frame"], c["other_frame"])
        elif b["not_at_target"] or c["not_at_target"]:
            row["verdict"] = "NOT AT TARGET FPS (base %d, candidate %d of their runs below %.0f fps at the lowest step)" % (
                b["not_at_target"], c["not_at_target"], TARGET_FPS)
        elif "median" not in b:
            row["verdict"] = "NO BASE SCORE (%d runs, %d discarded for load or CI, %d of them CI not checked)" % (
                b["n"], b["discarded"], b["ci_unchecked"])
        elif "median" not in c:
            row["verdict"] = "REGRESSION (base scored, candidate did not)"
        elif c["n_ok"] < c["n"]:
            row["verdict"] = "CANDIDATE FAILED %d OF %d RUNS (%s)" % (c["n"] - c["n_ok"], c["n"], ",".join(c["not_ok"]))
        elif b["n_ok"] != c["n_ok"]:
            row["verdict"] = "UNEQUAL N (base %d, candidate %d)" % (b["n_ok"], c["n_ok"])
        else:
            row["delta_pct"] = (c["median"] - b["median"]) / b["median"] * 100
            row["threshold_pct"] = max(3.0 if args.floor is None else args.floor, b["spread_pct"])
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
          "max(%.1f%%, base min-max spread)" % (base, cand, 3.0 if args.floor is None else args.floor))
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
