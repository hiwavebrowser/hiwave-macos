#!/usr/bin/env python3
"""The real-window SMOKE set in the gate tool (rw_set = "smoke"): one pass of scripts/gate/rw_smoke.txt, handed to
the driver through HIWAVE_RW_CHECKS; a smoke pass is valid with every smoke check present and nothing NOT RUN.

Pure Python standard library only (script-guards CI lane). Run: python3 scripts/tests/test_gate_rw_smoke.py
"""
import os
import re
import sys
import tempfile
import types
import unittest
import unittest.mock as mock
from pathlib import Path

GATE = Path(__file__).resolve().parents[1] / "gate"
sys.path.insert(0, str(GATE))
sys.path.insert(0, str(GATE.parents[1] / "tools" / "real_window"))
import config  # noqa: E402
import driver  # noqa: E402
import parse  # noqa: E402
import stages  # noqa: E402

ROOT = GATE.parents[1]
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

    def tip_stage(self, cargo_text, build_rc=0, rc=0, rw="ok", windows=()):
        """stage_realwindow of a tip run on this checkout, cargo, the screen and the driver replaced: (green, notes, commands)."""
        notes, ran = [], []

        class Ctx:
            wt = ROOT
            target = Path("/nonexistent/target")
            store = types.SimpleNamespace(cargo="cargo")
            note = log = staticmethod(lambda m, stamp=True: notes.append(m))

            def __init__(self):
                self.batch, self.logs = batch('rw_set = "smoke"'), {}
                self.batch.members[0].tip = True

            def cargo(self, name, args, timeout_s=0):
                ran.append(name)
                return build_rc

            def sh(self, name, argv, timeout_s=0, env=None, wait=True):
                ran.append(name)
                assert not wait, "it would wait for the real-window lock its own pass holds"
                self.logs[name] = cargo_text(re.findall(r"--test (\S+)", " ".join(argv)))
                return rc

            def logtext(self, name):
                return self.logs.get(name, "")

        def rw_pass(ctx, k, first=None):
            if first and not rw.startswith("held") and (why := first()):
                return "held: " + why
            ran.append("driver")
            return rw
        with mock.patch.object(stages, "rw_pass", rw_pass), mock.patch.dict(os.environ), \
                mock.patch.object(stages.smoke, "screen_windows", lambda: list(windows)):
            return stages.stage_realwindow(Ctx()), "\n".join(notes), ran

    def test_a_tip_gate_runs_every_window_test_and_a_skip_there_is_red(self):
        def log(skip="", lost=""):
            return lambda names: "".join("     Running tests/%s.rs (target/debug/deps/%s-1)\n%s\n" % (
                n, n, "skipped: no display in this session" if n == skip else "ok: it holds") for n in names if n != lost)
        ok, notes, ran = self.tip_stage(log())
        self.assertTrue(ok, notes)
        self.assertEqual(ran, ["build-windowtests-rustkit-engine", "build-windowtests-rustkit-viewhost",
                               "windowtests-rustkit-engine", "windowtests-rustkit-viewhost", "driver"])
        on_disk = sorted(p.stem for c in ("rustkit-engine", "rustkit-viewhost") for p in (ROOT / "crates" / c / "tests").glob("macos_*.rs"))
        self.assertEqual(sum(map(int, re.findall(r"rc 0, (\d+) tests", notes))), len(on_disk))
        ok, notes, ran = self.tip_stage(log(skip="macos_live_click"))
        self.assertFalse(ok)
        self.assertIn("RED window tests: macos_live_click skipped itself (skipped: no display in this session)", notes)
        self.assertIn("driver", ran)   # the rest of the window phase still runs
        self.assertIn("RED window tests: macos_set_bounds did not run", self.tip_stage(log(lost="macos_set_bounds"))[1])
        self.assertIn("RED window tests: rustkit-engine's do not build", self.tip_stage(log(), build_rc=101)[1])
        failed = lambda names: log()(names) + "error: 1 target failed:\n    `-p rustkit-engine --test macos_live_click`\n"  # noqa: E731
        self.assertIn("rc 101, failed: macos_live_click", self.tip_stage(failed, rc=101)[1])

    def test_a_window_nobody_could_use_runs_neither_and_a_batch_does_not_run_them(self):
        ok, notes, ran = self.tip_stage(lambda names: "", rw="held: the machine was in use for 30 min")
        self.assertFalse(ok)
        self.assertIn("HELD rw1", notes)
        self.assertNotIn("RED window tests", notes)
        self.assertEqual([r for r in ran if r.startswith("windowtests")], [])

    DIALOG = ["UserNotificationCenter", 0, 1, 1075, 203, 410, 400]

    def test_a_system_window_that_comes_up_during_the_window_part_is_no_red_and_no_pass(self):
        lost = lambda names: ""  # noqa: E731 - none of them started
        ok, notes, ran = self.tip_stage(lost, windows=[self.DIALOG])
        self.assertFalse(ok)
        self.assertRegex(notes, r"HELD rw1: held: window part not judged: a system window covers the test area \(UserNotificationCenter\)"
                                r"; not touched; seen before that: macos_\w+ did not run")
        self.assertNotIn("RED", notes)
        self.assertNotIn("driver", ran)
        fine = lambda names: "".join("     Running tests/%s.rs (x)\nok\n" % n for n in names)  # noqa: E731
        ok, notes, _ = self.tip_stage(fine, rw="red: 3 check(s) failed", windows=[self.DIALOG])
        self.assertFalse(ok)
        self.assertIn("not touched; seen before that: red: 3 check(s) failed", notes)
        self.assertNotIn("RED", notes)
        # with nothing in the way the same two are red
        self.assertIn("RED window tests", self.tip_stage(lost)[1])
        self.assertIn("RED rw1: red: 3 check(s) failed", self.tip_stage(fine, rw="red: 3 check(s) failed")[1])
        # tests that do not build are red with a window in the way too
        self.assertIn("RED window tests: rustkit-engine's do not build", self.tip_stage(lost, build_rc=101, windows=[self.DIALOG])[1])

    def test_a_pass_does_not_start_under_a_system_window(self):
        with tempfile.TemporaryDirectory() as d:
            pre = Path(d) / "pre"
            pre.write_text("#!/bin/sh\necho '{\"display_asleep\": false, \"screen_locked\": false}'\n")
            pre.chmod(0o755)
            quiet = lambda *a: None  # noqa: E731
            ctx = types.SimpleNamespace(batch=batch('rw_set = "smoke"'), store=types.SimpleNamespace(lock=Path(d) / "lock", hwdrive_pre=pre),
                                        load_max=1e9, wait_lock=quiet, wait_load=quiet, wait_hid=quiet)
            began = []
            with mock.patch.object(stages, "COVER_WAIT_S", 0), mock.patch.object(stages.smoke, "screen_windows", lambda: [self.DIALOG]):
                r = stages.rw_pass(ctx, 1, lambda: began.append(1) or "")
            self.assertEqual(r, "held: window part not judged: a system window covers the test area (UserNotificationCenter); not touched")
            self.assertEqual(began, [])
            self.assertFalse(ctx.store.lock.exists())
            # one that comes up while the window tests run: the lock goes back, the driver does not start
            with mock.patch.object(stages.smoke, "screen_windows", lambda: []):
                ctx.dir = Path(d)
                self.assertEqual(stages.rw_pass(ctx, 1, lambda: "window part not judged: x"), "held: window part not judged: x")
            self.assertFalse(ctx.store.lock.exists())

    def test_the_tests_own_words_for_a_skip_are_found_and_other_words_are_not(self):
        for said in ("skipped: no display in this session", "SKIPPED canvas_gpu: no GPU adapter", "Skipping test: no engine (NoAdapter)",
                     "SKIP: no GPU adapter", "HIWAVE_GC_POLICY is set: skipped (this test checks the default policy)"):
            self.assertTrue(parse.SKIP.search(said), said)
        for said in ("layout-skipped 4, chatter", "ok: clicks in a real window reach the link under them", "the skipper"):
            self.assertFalse(parse.SKIP.search(said), said)

    def test_auto_is_the_smoke_set_and_an_explicit_choice_wins(self):
        for text, want in (("", "smoke"), ('rw_set = "smoke"', "smoke"), ('rw_set = "full"', "full")):
            class Ctx:
                batch = batch(text)
            self.assertEqual(stages.resolve_rw_set(Ctx), want)


if __name__ == "__main__":
    unittest.main()
