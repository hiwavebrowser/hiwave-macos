#!/usr/bin/env python3
"""RS-PAIR on replay (scripts/gate/rs_pair_replay.py) gates a batch; the live pair (rs_pair.py compare --report-only)
is a report (review/gate redesign, 2026-12-21). The judge works on each site's four replay runs, A0 B1 A2 B3: a loss
must reproduce in both candidate runs against both develop runs.

Pure Python standard library only (script-guards CI lane).
Run: python3 scripts/tests/test_gate_rs_pair_replay.py
"""
import io
import json
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path

GATE = Path(__file__).resolve().parents[1] / "gate"
sys.path.insert(0, str(GATE))
import rs_pair  # noqa: E402
import rs_pair_replay as rr  # noqa: E402

WORDS = {"news", "today", "world", "sport", "weather"}


def r(loads=True, words=WORDS, cut=None):
    return {"loads": loads, "words": set(words) if loads else set(), "cut": cut}


class Judge(unittest.TestCase):
    def test_same_on_both_arms_is_green(self):
        self.assertEqual(rr.judge("s", [r(), r(), r(), r()])[0], [])

    def test_loads_lost_in_both_candidate_runs_is_lost(self):
        self.assertEqual(rr.judge("s", [r(), r(False), r(), r(False)])[0], ["s:loads"])

    def test_a_loss_in_one_candidate_run_only_is_a_note(self):
        lost, notes = rr.judge("s", [r(), r(False), r(), r()])
        self.assertEqual(lost, [])
        self.assertTrue(any("not reproduced" in n for n in notes))

    def test_readable_lost_in_both_candidate_runs_is_lost(self):
        self.assertEqual(rr.judge("s", [r(), r(words={"news"}), r(), r(words={"today"})])[0], ["s:readable"])

    def test_develops_own_text_unstable_is_not_judged(self):
        lost, notes = rr.judge("s", [r(), r(words=set()), r(words={"news"}), r(words=set())])
        self.assertEqual(lost, [])
        self.assertTrue(any("unstable" in n for n in notes))

    def test_a_develop_cut_is_not_comparable_and_a_candidate_only_cut_in_both_runs_is_lost(self):
        self.assertEqual(rr.judge("s", [r(cut="settle"), r(), r(), r()])[0], [])
        self.assertEqual(rr.judge("s", [r(), r(cut="settle"), r(), r(cut="settle")])[0], ["s:cut"])

    def test_develop_not_loading_leaves_the_site_unjudged(self):
        self.assertEqual(rr.judge("s", [r(False), r(False), r(), r(False)])[0], [])


class LiveReportOnly(unittest.TestCase):
    def arm(self, root, name, loads):
        d = Path(root) / name
        d.mkdir()
        (d / "github.json").write_text(json.dumps({"site": "github", "loads": {"pass": loads},
                                                   "readable": {"pass": True}, "looks_right": {"pass": True}}))

    def test_a_live_loss_with_report_only_exits_0_and_says_report(self):
        with tempfile.TemporaryDirectory() as t:
            self.arm(t, "base", True)
            self.arm(t, "cand", False)
            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = rs_pair.main(["compare", t, "--report-only"])
            self.assertEqual(rc, 0)
            self.assertTrue(buf.getvalue().strip().endswith("RS-PAIR LIVE REPORT (report-only): lost ['github:loads']"))
            with redirect_stdout(io.StringIO()):
                self.assertEqual(rs_pair.main(["compare", t]), 1)   # without the flag the verdict still gates


if __name__ == "__main__":
    unittest.main()
