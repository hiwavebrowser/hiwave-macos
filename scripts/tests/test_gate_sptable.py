#!/usr/bin/env python3
"""The gate tool's full Speedometer table (scripts/gate/sptable.py): every workload, base and head medians and the
change, sorted faster first, extra arms; and the same runs as tools/stress/report.py (an invalid or load-discarded
record moves no median, records are grouped by their label field).

Pure Python standard library only (script-guards CI lane). Run: python3 scripts/tests/test_gate_sptable.py
"""
import json
import sys
import tempfile
import unittest
from pathlib import Path

GATE = Path(__file__).resolve().parents[1] / "gate"
sys.path.insert(0, str(GATE))
import sptable  # noqa: E402

N = [0]


def rec(d, label, score, subs, status="ok", load=1.0, name=None):
    N[0] += 1
    r = {"schema": 1, "suite": "speedometer", "engine": "hiwave-headless", "label": label, "partial": False,
         "live_turn_budget_ms": None, "load_avg_before": [load, load, load], "status": status, "score": score,
         "sub_scores": subs, "binary_sha1": "0" * 40, "suite_sha": "1" * 40, "wall_s": 400}
    (Path(d) / ("speedometer_hiwave-headless_%s_2026120%dT000000.json" % (name or label, N[0]))).write_text(json.dumps(r))


class Table(unittest.TestCase):
    def test_every_workload_with_medians_and_change_sorted_faster_first(self):
        with tempfile.TemporaryDirectory() as d:
            for a, b in ((100, 400), (110, 420), (90, 380)):
                rec(d, "base", 0.75, {"Vue": a, "jQuery": b, "Flat": 50})
            for a, b in ((130, 360), (120, 350), (125, 370)):
                rec(d, "head", 0.76, {"Vue": a, "jQuery": b, "Flat": 50})
                rec(d, "gc", 0.74, {"Vue": 100, "jQuery": 400, "Flat": 50})
            t = sptable.table(Path(d), "base", "head", ["gc"])
            lines = t.splitlines()
            self.assertIn("| workload | base (ms) | head (ms) | change | gc (ms) | vs base |", lines)
            self.assertIn("|---|---|---|---|---|---|", lines)
            rows = [l for l in lines if l.startswith("| ") and "workload" not in l]
            self.assertEqual([r.split(" | ")[0][2:] for r in rows], ["jQuery", "Flat", "Vue"])
            self.assertIn("| Vue | 100 | 125 | +25.0% | 100 | +0.0% |", rows)
            self.assertIn("median 0.7600 (+1.33%, higher is better)", t)

    def test_invalid_and_load_discarded_records_move_no_median_and_are_counted(self):
        with tempfile.TemporaryDirectory() as d:
            rec(d, "base", 0.75, {"Vue": 100})
            rec(d, "head", 0.76, {"Vue": 120})
            rec(d, "head", None, {"Vue": 9999}, status="invalid")     # run.py nulls the score, keeps sub_scores
            rec(d, "head", 0.10, {"Vue": 8888}, load=9.0)              # over report.py's load limit
            t = sptable.table(Path(d), "base", "head")
            self.assertIn("| Vue | 100 | 120 | +20.0% |", t)
            self.assertIn("left out: 1 invalid, 1 load", t)

    def test_a_label_does_not_pick_up_a_longer_one_and_a_missing_workload_says_so(self):
        with tempfile.TemporaryDirectory() as d:
            rec(d, "base", 0.75, {"Vue": 100, "Only-base": 10})
            rec(d, "head", 0.76, {"Vue": 110})
            rec(d, "head_gc", 0.50, {"Vue": 500}, name="head_gc")
            t = sptable.table(Path(d), "base", "head")
            self.assertIn("| Vue | 100 | 110 | +10.0% |", t)
            self.assertIn("| Only-base | 10 | missing | - |", t)

    def test_a_missing_arm_is_an_error(self):
        with tempfile.TemporaryDirectory() as d:
            rec(d, "base", 0.75, {"Vue": 1})
            with self.assertRaises(SystemExit):
                sptable.table(Path(d), "base", "head")


if __name__ == "__main__":
    unittest.main()
