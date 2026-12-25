#!/usr/bin/env python3
"""What a stage of the gate did not measure is never read as good (scripts/gate/stages.py): the campaign, the site A/B, the
animation leg. The board's own: test_gate_board.py.

Until 2026-12-25 a campaign whose base arm wrote nothing had "0 movers", a site only the candidate could not capture was
left out, and an animation leg in which nothing ran was green.

Pure Python standard library only (script-guards CI lane).
Run: python3 scripts/tests/test_gate_unmeasured.py
"""
import sys
import unittest
import unittest.mock as mock
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_gate_rulings  # noqa: E402
from test_gate_rulings import stages  # noqa: E402

PASS = {"diff_pct": 0.2, "passed": True}
FAILED = {"diff_pct": None, "passed": False}


class Campaign(test_gate_rulings.Base):
    def judge(self, base, head):
        files = lambda res: {c + "/frame.ppm": "1" for c in res}  # noqa: E731
        with mock.patch.object(stages, "campaign_arm", lambda ctx, arm, binary: (files(base), base) if arm == "base" else (files(head), head)), \
                mock.patch.object(stages.shutil, "copy2"), mock.patch.object(stages, "attribute", return_value=True):
            return stages.stage_campaign(self.ctx)

    def test_the_same_pages_in_both_arms_are_green(self):
        self.assertTrue(self.judge({"a": PASS, "b": PASS}, {"a": PASS, "b": PASS}))
        self.assertNotIn("RED", self.times())

    def test_an_arm_without_a_result_is_red(self):
        for base, head, arm in (({}, {"a": PASS}, "base"), ({"a": PASS}, {}, "head"), ({}, {}, "base")):
            self.assertFalse(self.judge(base, head), (base, head))
            self.assertIn("RED campaign: not measured: the %s arm has no result at all" % arm, self.times())

    def test_a_page_only_one_arm_has_is_red_and_named(self):
        self.assertFalse(self.judge({"a": PASS}, {"a": PASS, "new": FAILED}))
        self.assertIn("RED campaign: not measured: new: only the head arm has a result", self.times())

    def test_a_page_neither_arm_could_compare_is_red(self):
        self.assertFalse(self.judge({"a": PASS, "b": FAILED}, {"a": PASS, "b": FAILED}))
        self.assertIn("RED campaign: not measured: b: neither arm has a diff", self.times())


class SiteAB(test_gate_rulings.Base):
    def judge(self, *shots, sites=None):
        """ab_live on one line for each A, B, A, B of `shots`: "x" is a capture, "-" a failed one."""
        px = stages.RawPixels(1, 1, b"\0\0\0")
        text = "".join(stages.ab_line("site%d" % i, [px if c == "x" else None for c in s], [None] * 4) + "\n" for i, s in enumerate(shots))
        table = self.tmp / "ab.txt"
        table.write_text(text)
        with mock.patch.object(stages, "ab_pass", return_value=table):
            return stages.ab_live(self.ctx, [{"id": "site%d" % i} for i in range(sites or len(shots))], None, None)

    def test_a_site_only_the_candidate_cannot_capture_is_red(self):
        self.assertFalse(self.judge("xxxx", "xxxx", "x-x-"))
        self.assertIn("RED A/B site2: the candidate's captures failed where develop's ran", self.times())

    def test_one_failed_candidate_capture_is_to_judge(self):
        self.assertTrue(self.judge("xxxx", "xxxx", "xxx-"))
        self.assertIn("NOTE-JUDGE A/B site2: one of the candidate's two captures failed", self.times())

    def test_a_site_develop_cannot_capture_either_is_a_note(self):
        self.assertTrue(self.judge("xxxx", "xxxx", "----", "-xxx"))
        self.assertIn("NOTE A/B site2: not compared, 4 of 4 captures failed", self.times())
        self.assertIn("NOTE A/B site3: not compared, 1 of 4 captures failed", self.times())
        self.assertNotIn("NOTE-JUDGE", self.times())

    def test_most_sites_without_a_score_or_a_site_without_a_row_is_to_judge(self):
        self.assertTrue(self.judge("----", "----", "xxxx"))
        self.assertIn("NOTE-JUDGE A/B: 3 of 3 sites have a row, 2 of them not compared", self.times())
        self.assertTrue(self.judge("xxxx", sites=2))
        self.assertIn("NOTE-JUDGE A/B: 1 of 2 sites have a row, 0 of them not compared", self.times())

    def test_captures_that_all_ran_add_nothing(self):
        self.assertTrue(self.judge("xxxx", "xxxx"))
        self.assertEqual(self.times(), "")


class Animation(test_gate_rulings.Base):
    def judge(self, *verdicts):
        import anim
        with mock.patch.object(anim, "run_leg", return_value=[(v, "fixture%d" % i) for i, v in enumerate(verdicts)]), \
                mock.patch.object(type(self.ctx), "wait_load", lambda *a, **k: None):
            return stages.stage_anim(self.ctx)

    def test_a_leg_that_compared_nothing_is_red(self):
        for verdicts in ((), ("note", "note")):
            self.assertFalse(self.judge(*verdicts))
            self.assertIn("RED anim: nothing measured", self.times())

    def test_one_fixture_that_ran_in_both_arms_is_a_measurement(self):
        self.assertTrue(self.judge("note", "ok"))
        self.assertNotIn("RED", self.times())


if __name__ == "__main__":
    unittest.main()
