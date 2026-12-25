#!/usr/bin/env python3
"""Benchmark TREND check over develop landings (TEST-CADENCE, the owner 2026-12-17).

The rule: one PR's or one landing's benchmark dip never holds anything and never triggers a rerun (the owner's example:
census2x 54,305 -> 53,500). Benchmark numbers on a PR and on a landing are report-only. What this file adds is the
other half: when several landings in a row get worse, or the rolling series is clearly heading down, it prints a
TREND row naming the landing range, so someone bisects it. Correctness losses (a lost PASS, a SMOKE FAIL, a lost
site) are judged by the gate as before; nothing here touches them.

    trend.py add SERIES --landing ID --suite NAME --value X [--lower-is-better] [--when ISO]
    trend.py add-record SERIES RECORD.json --landing ID     # a tools/stress/run.py record or a census2x result
    trend.py check SERIES [--noise SUITE=PCT ...] [--state STATE.json]

SERIES is a JSONL file, one line per run, in landing order; several runs of a suite on one landing (Speedometer x3)
are one point, their median. `check` prints one line per suite and,
when a rule fires, a `TREND ...` line; with --state it prints a TREND only when its range is new or has grown since
the last check (so the per-landing job posts it once). It always exits 0: a trend is a finding, not a gate.

THE RULES (per suite; "worse" is lower for scores, higher for times; noise N is the suite's run-to-run range in
percent: --noise, else NOISE_PCT below, which come from the committed controls and the nightly's control runs):

  RUN    the last K >= RUN_MIN (4) landings are each worse than the one before, and the series fell by at least
         RUN_TOTAL_X (2) x N from the landing before the run to the last one. Range: the first worse landing to
         the last.
  SLOPE  over the last WINDOW (10) landings (at least WINDOW_MIN = 8 present), the median of the newer half is worse
         than the median of the older half by at least SLOPE_X (2) x N, and the Theil-Sen slope over the window
         points the same way. Range: the window.

A MotionMark record says the size of the frame it drew in (`frame_sizes`). One with another size than expected is not
added (`not_comparable`), and a suite's rules read only the rows since its frame last changed size: a row without a size
is from before the runner read it (HiWave's frame was 300x150 instead of 900x600 until 83788c161).

A single dip cannot fire either rule: RUN needs four declines in a row and SLOPE compares medians of five, which one
landing barely moves. A dip that recovers breaks the run.
"""
from __future__ import annotations

import argparse
import json
import statistics
import sys
from pathlib import Path

RUN_MIN = 4
RUN_TOTAL_X = 2.0
WINDOW = 10
WINDOW_MIN = 8
SLOPE_X = 2.0
# Run-to-run range per suite, percent. Speedometer: the aftermath control (2026-12-02, -0.45..+0.47 per round, so
# about 1%); census2x: three same-build runs on 12-17 agreed within 0.24% (25.31-25.37), widened for page-set and
# Chrome-reference changes; MotionMark and JetStream: wider until the nightly's controls settle them.
NOISE_PCT = {"census2x": 1.5, "speedometer": 1.0, "motionmark": 3.0, "jetstream": 2.0}
DEFAULT_NOISE = 2.0


def load(series: Path) -> list[dict]:
    if not series.exists():
        return []
    out = []
    for line in series.read_text().splitlines():
        line = line.strip()
        if line:
            try:
                out.append(json.loads(line))
            except ValueError:
                continue
    return out


def append(series: Path, rec: dict) -> None:
    series.parent.mkdir(parents=True, exist_ok=True)
    with open(series, "a") as f:
        f.write(json.dumps(rec, sort_keys=True) + "\n")


def value_of(record: dict):
    """(suite, score) from a run.py record (status ok, positive score) or a census2x result (`summary` block);
    (suite, None) when it has no usable score."""
    s = record.get("summary") if isinstance(record.get("summary"), dict) else None
    if s is not None:
        v = s.get("score")
        return "census2x", (float(v) if isinstance(v, (int, float)) and not isinstance(v, bool) and v > 0 else None)
    suite = record.get("suite")
    v = record.get("score")
    ok = record.get("status") == "ok" and not record.get("not_comparable") and isinstance(v, (int, float)) and not isinstance(v, bool) and v > 0
    return suite, (float(v) if ok else None)


def frame_of(record: dict) -> str | None:
    """The one viewport every test of a MotionMark record drew in, as "900x600"; None when it was not read or differs, and
    for the other suites, whose work does not depend on it (their series would start again where the reading began)."""
    if record.get("suite") != "motionmark":
        return None
    seen = {tuple((size or {}).get("viewport") or ()) for size in (record.get("frame_sizes") or {}).values()}
    one = seen.pop() if len(seen) == 1 else ()
    return "%sx%s" % one if len(one) == 2 else None


def since_frame_change(rows: list[dict]) -> list[dict]:
    """The last rows (landing order) that share one frame size."""
    i = len(rows)
    while i and rows[i - 1].get("frame") == rows[-1].get("frame"):
        i -= 1
    return rows[i:]


def theil_sen(ys: list[float]) -> float:
    slopes = [(ys[j] - ys[i]) / (j - i) for i in range(len(ys)) for j in range(i + 1, len(ys))]
    return statistics.median(slopes) if slopes else 0.0


def pct(a: float, b: float) -> float:
    return (b - a) / a * 100.0 if a else 0.0


def check_suite(rows: list[dict], noise: float) -> list[dict]:
    """The rules that fire for one suite's rows (landing order): [{rule, first, last, from, to, change_pct, n}]."""
    if not rows:
        return []
    lower = bool(rows[-1].get("lower_is_better"))
    sign = -1.0 if lower else 1.0          # worse = sign * change < 0
    vals = [float(r["value"]) for r in rows]
    out = []
    # RUN: count consecutive worse steps ending at the last landing
    k = 0
    for i in range(len(vals) - 1, 0, -1):
        if sign * (vals[i] - vals[i - 1]) < 0:
            k += 1
        else:
            break
    if k >= RUN_MIN:
        start = len(vals) - 1 - k          # the landing before the run
        change = pct(vals[start], vals[-1])
        if sign * change <= -RUN_TOTAL_X * noise:
            out.append({"rule": "RUN", "first": rows[start + 1]["landing"], "last": rows[-1]["landing"],
                        "before": rows[start]["landing"], "from": vals[start], "to": vals[-1],
                        "change_pct": round(change, 2), "n": k})
    w = rows[-WINDOW:]
    if len(w) >= WINDOW_MIN:
        wv = [float(r["value"]) for r in w]
        half = len(wv) // 2
        old, new = statistics.median(wv[:len(wv) - half]), statistics.median(wv[len(wv) - half:])
        change = pct(old, new)
        if sign * change <= -SLOPE_X * noise and sign * theil_sen(wv) < 0:
            out.append({"rule": "SLOPE", "first": w[0]["landing"], "last": w[-1]["landing"], "before": None,
                        "from": old, "to": new, "change_pct": round(change, 2), "n": len(w)})
    return out


def trend_line(suite: str, t: dict, noise: float) -> str:
    if t["rule"] == "RUN":
        return ("TREND %s: %d landings in a row worse, %.6g -> %.6g (%+.2f%%, noise %.1f%%); bisect between %s "
                "(last good) and %s: landings %s..%s" % (suite, t["n"], t["from"], t["to"], t["change_pct"], noise,
                                                        t["before"], t["last"], t["first"], t["last"]))
    return ("TREND %s: rolling median of the last %d landings down %.6g -> %.6g (%+.2f%%, noise %.1f%%), slope "
            "down; landings %s..%s" % (suite, t["n"], t["from"], t["to"], t["change_pct"], noise, t["first"], t["last"]))


def check(series: Path, noise_over: dict, state: Path | None) -> list[str]:
    rows = load(series)
    # several runs of one suite on one landing (Speedometer x3) count as one point: their median
    grouped: dict = {}
    for r in rows:
        if isinstance(r.get("value"), (int, float)) and not isinstance(r.get("value"), bool) and r.get("suite"):
            grouped.setdefault(r["suite"], {}).setdefault(r["landing"], []).append(r)
    by = {suite: [{"landing": lid, "suite": suite, "value": statistics.median(float(x["value"]) for x in rs),
                   "lower_is_better": bool(rs[-1].get("lower_is_better")), "runs": len(rs), "frame": rs[-1].get("frame")}
                  for lid, rs in per.items()]
          for suite, per in grouped.items()}
    seen = json.loads(state.read_text()) if state and state.exists() else {}
    lines, new_seen = [], dict(seen)
    for suite in sorted(by):
        noise = noise_over.get(suite, NOISE_PCT.get(suite, DEFAULT_NOISE))
        rs = since_frame_change(by[suite])
        if len(rs) < len(by[suite]):
            lines.append("%s: frame %s since %s (%s before): earlier rows are not compared" % (
                suite, rs[0]["frame"], rs[0]["landing"], by[suite][-len(rs) - 1]["frame"] or "not read"))
        fired = check_suite(rs, noise)
        last = rs[-1]
        prev = rs[-2] if len(rs) > 1 else None
        lines.append("%s: %s %.6g%s (report-only)" % (
            suite, last["landing"], float(last["value"]),
            (" (%+.2f%% vs %s)" % (pct(float(prev["value"]), float(last["value"])), prev["landing"])) if prev else ""))
        for t in fired:
            key = "%s/%s" % (suite, t["rule"])
            rng = [t["first"], t["last"]]
            if state is not None and seen.get(key) == rng:
                continue
            new_seen[key] = rng
            lines.append(trend_line(suite, t, noise))
    if state is not None:
        state.parent.mkdir(parents=True, exist_ok=True)
        state.write_text(json.dumps(new_seen, indent=1, sort_keys=True))
    return lines


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    a1 = sub.add_parser("add")
    a1.add_argument("series")
    a1.add_argument("--landing", required=True)
    a1.add_argument("--suite", required=True)
    a1.add_argument("--value", type=float, required=True)
    a1.add_argument("--lower-is-better", action="store_true")
    a1.add_argument("--when", default="")
    a2 = sub.add_parser("add-record")
    a2.add_argument("series")
    a2.add_argument("record")
    a2.add_argument("--landing", required=True)
    a2.add_argument("--when", default="")
    a3 = sub.add_parser("check")
    a3.add_argument("series")
    a3.add_argument("--noise", action="append", default=[], help="SUITE=PCT (repeatable)")
    a3.add_argument("--state")
    a = ap.parse_args(argv)
    if a.cmd == "add":
        append(Path(a.series), {"landing": a.landing, "suite": a.suite, "value": a.value,
                                "lower_is_better": a.lower_is_better, "when": a.when})
        return 0
    if a.cmd == "add-record":
        try:
            rec = json.loads(Path(a.record).read_text())
        except (OSError, ValueError) as e:
            print("trend: cannot read %s: %s" % (a.record, e), file=sys.stderr)
            return 2
        suite, v = value_of(rec)
        if not suite or v is None:
            print("trend: %s has no usable score (status %s%s); not added" % (
                a.record, rec.get("status"), "; not comparable: " + rec["not_comparable"] if rec.get("not_comparable") else ""))
            return 0
        append(Path(a.series), {"landing": a.landing, "suite": suite, "value": v, "lower_is_better": False,
                                "when": a.when, **({"frame": frame_of(rec)} if frame_of(rec) else {})})
        return 0
    noise = {}
    for n in a.noise:
        k, _, v = n.partition("=")
        noise[k] = float(v)
    for line in check(Path(a.series), noise, Path(a.state) if a.state else None):
        print(line)
    return 0


if __name__ == "__main__":
    sys.exit(main())
