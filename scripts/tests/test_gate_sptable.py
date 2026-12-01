#!/usr/bin/env python3
"""The gate tool's full Speedometer table (scripts/gate/sptable.py): every workload, base and head medians and the
change, sorted faster first, plus optional extra arms.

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


def rec(d, label, i, score, subs):
    (Path(d) / ("speedometer_hiwave-headless_%s_2026120%dT000000.json" % (label, i))).write_text(
        json.dumps({"score": score, "sub_scores": subs}))


class Table(unittest.TestCase):
    def test_every_workload_with_medians_and_change_sorted_faster_first(self):
        with tempfile.TemporaryDirectory() as d:
            for i, (a, b) in enumerate(((100, 400), (110, 420), (90, 380)), 1):
                rec(d, "base", i, 0.75, {"Vue": a, "jQuery": b, "Flat": 50})
            for i, (a, b) in enumerate(((130, 360), (120, 350), (125, 370)), 1):
                rec(d, "head", i, 0.76, {"Vue": a, "jQuery": b, "Flat": 50})
                rec(d, "gc", i, 0.74, {"Vue": 100, "jQuery": 400, "Flat": 50})
            t = sptable.table(Path(d), "base", "head", ["gc"])
            lines = t.splitlines()
            self.assertIn("| workload | base (ms) | head (ms) | change | gc (ms) | vs base |", lines)
            self.assertIn("|---|---|---|---|---|---|", lines)
            rows = [l for l in lines if l.startswith("| ") and "workload" not in l]
            self.assertEqual([r.split(" | ")[0][2:] for r in rows], ["jQuery", "Flat", "Vue"])   # faster first
            self.assertIn("| Vue | 100 | 125 | +25.0% | 100 | +0.0% |", rows)
            self.assertIn("median 0.7600 (+1.33%)", t)

    def test_a_missing_arm_is_an_error(self):
        with tempfile.TemporaryDirectory() as d:
            rec(d, "base", 1, 0.75, {"Vue": 1})
            with self.assertRaises(SystemExit):
                sptable.table(Path(d), "base", "head")


if __name__ == "__main__":
    unittest.main()
