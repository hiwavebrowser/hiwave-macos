#!/usr/bin/env python3
"""The real-window SMOKE set in the gate tool (rw_set = "smoke"): one pass of scripts/gate/rw_smoke.txt, handed to
the driver through HIWAVE_RW_CHECKS; a smoke pass is valid with every smoke check present and nothing NOT RUN.

Pure Python standard library only (script-guards CI lane). Run: python3 scripts/tests/test_gate_rw_smoke.py
"""
import os
import sys
import unittest
from pathlib import Path

GATE = Path(__file__).resolve().parents[1] / "gate"
sys.path.insert(0, str(GATE))
sys.path.insert(0, str(GATE.parents[1] / "tools" / "real_window"))
import config  # noqa: E402
import driver  # noqa: E402
import stages  # noqa: E402

SEAT = {"display_asleep": False, "screen_locked": False}


def batch(extra=""):
    return config.parse('number = 1\nbase = "%s"\nbase_tree = "%s"\nworktree = "/x"\n%s\n[[member]]\npr = 1\nhead = "%s"\n'
                        % ("a" * 40, "b" * 40, extra, "c" * 40))


class Smoke(unittest.TestCase):
    def test_the_campaign_and_the_board_run_only_at_night_or_when_asked(self):
        names = lambda text: [n for n, _, _ in stages.stages(batch(text))]  # noqa: E731
        self.assertFalse({"campaign", "board"} & set(names('tier = "full"')))
        self.assertLess({"campaign", "board"}, set(names('tier = "full"\nnightly_checks = true')))

    def test_rustkit_http_is_a_gate_suite(self):
        # its lib tests ran only in Develop Compile, which is compile-only since TEST-CADENCE
        self.assertIn(("http", "test -p rustkit-http --lib", 1800), stages.SUITES)

    def test_the_smoke_set_is_known_to_the_driver(self):
        smoke = stages.rw_smoke_checks()
        self.assertGreaterEqual(len(smoke), 8)
        self.assertEqual([c for c in smoke if c not in driver.Driver.CHECKS], [])

    def test_rw_set_parses_and_defaults_to_auto(self):
        self.assertEqual(batch().rw_set, "auto")
        self.assertEqual(batch('rw_set = "smoke"').rw_set, "smoke")
        self.assertEqual(batch('rw_set = "full"').rw_set, "full")
        with self.assertRaises(config.ConfigError):
            batch('rw_set = "some"')

    def test_smoke_validity_wants_every_smoke_check_and_nothing_not_run(self):
        b = batch('rw_set = "smoke"')
        all_ran = {"seat": SEAT, "tally": {"PASS": 80, "FAIL": 1},
                   "assertions": [{"check": c, "status": "PASS"} for c in stages.rw_smoke_checks()]}
        self.assertEqual(stages.rw_invalid(b, all_ran), "")
        short = dict(all_ran, assertions=all_ran["assertions"][1:])
        self.assertIn("smoke checks missing", stages.rw_invalid(b, short))
        self.assertIn("NOT RUN", stages.rw_invalid(b, dict(all_ran, tally={"PASS": 79, "NOT RUN": 1})))
        self.assertIn("display", stages.rw_invalid(b, dict(all_ran, seat={"display_asleep": True})))

    def test_full_validity_wants_every_check_the_driver_was_asked_to_run(self):
        b = batch('rw_set = "full"')
        rows = [{"check": c, "status": "PASS"} for c in ("h1", "h2", "h3")]
        full = {"seat": SEAT, "tally": {"PASS": 3}, "asked": ["h1", "h2", "h3"], "assertions": rows}
        self.assertEqual(stages.rw_invalid(b, full), "")
        self.assertIn("checks missing: ['h3']", stages.rw_invalid(b, dict(full, assertions=rows[:2])))
        self.assertIn("NOT RUN", stages.rw_invalid(b, dict(full, tally={"PASS": 2, "NOT RUN": 1})))
        self.assertIn("no list", stages.rw_invalid(b, {k: v for k, v in full.items() if k != "asked"}))
        self.assertFalse(hasattr(b, "rw_total"))   # no hand-kept count to go stale (573 while the set had 596)

    def test_the_driver_writes_the_checks_it_was_asked_to_run(self):
        d = driver.Driver.__new__(driver.Driver)
        d.binary, d.pre, d.fixture, d.asked = "app", SEAT, None, ["h1", "h2"]
        d.results = [("h1", "x", "PASS", "", None)]
        self.assertEqual(d.summarise()[1]["asked"], ["h1", "h2"])

    def test_the_stage_hands_the_smoke_set_to_the_driver_and_runs_one_pass(self):
        calls = []

        class Ctx:
            def __init__(self, b):
                self.batch, self.notes = b, []

            def note(self, m):
                self.notes.append(m)

            def log(self, m, stamp=True):
                self.notes.append(m)
        orig = stages.rw_pass
        stages.rw_pass = lambda ctx, k: calls.append((k, os.environ.get("HIWAVE_RW_CHECKS"))) or "ok"
        try:
            self.assertTrue(stages.stage_realwindow(Ctx(batch('rw_set = "smoke"'))))
            self.assertEqual(calls, [(1, ",".join(stages.rw_smoke_checks()))])
            calls.clear()
            self.assertTrue(stages.stage_realwindow(Ctx(batch('rw_set = "full"'))))
            self.assertEqual(calls, [(1, None), (2, None)])
        finally:
            stages.rw_pass = orig
            os.environ.pop("HIWAVE_RW_CHECKS", None)

    def test_auto_is_the_smoke_set_and_an_explicit_choice_wins(self):
        for text, want in (("", "smoke"), ('rw_set = "smoke"', "smoke"), ('rw_set = "full"', "full")):
            class Ctx:
                batch = batch(text)
            self.assertEqual(stages.resolve_rw_set(Ctx), want)


if __name__ == "__main__":
    unittest.main()
