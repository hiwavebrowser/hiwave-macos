#!/usr/bin/env python3
"""Known-flake reruns in the gate tool (scripts/gate/flaky.py): one rerun by exact name for a failure on
scripts/gate/known-flaky.txt, a NOTE when it passes, RED when it fails again or is not on the list, and
counts that add the rerun's passes.

Pure Python standard library only (script-guards CI lane). Run: python3 scripts/tests/test_gate_flaky.py
"""
import sys
import tempfile
import unittest
from pathlib import Path

GATE = Path(__file__).resolve().parents[1] / "gate"
sys.path.insert(0, str(GATE))
import flaky  # noqa: E402
import linux  # noqa: E402
import stages  # noqa: E402

FST = "frame_stage_timer_tests::a_frame_documents_relayout_books_each_stage_on_the_page_thread"
KNOWN = {FST: "FLK-FST"}


def failed_log(passed, failed_names):
    lines = ["test %s ... FAILED" % n for n in failed_names]
    lines.append("test result: FAILED. %d passed; %d failed; 1 ignored; 0 measured; 0 filtered out" % (passed, len(failed_names)))
    return "\n".join(lines)


def ok_log(name):
    return "test %s ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 3082 filtered out" % name


class Ctx:
    def __init__(self, root, answers):
        self.dir, self.answers, self.calls, self.notes, self.logs = Path(root), answers, [], [], {}
        (self.dir / "logs").mkdir(parents=True, exist_ok=True)

    def cargo(self, name, args, timeout_s=3600, env=None):
        self.calls.append((name, args))
        rc, text = self.answers[name]
        self.logs[name] = text
        return rc

    def logtext(self, name):
        return self.logs.get(name, "")

    def note(self, msg):
        self.notes.append(msg)

    def log(self, msg, stamp=True):
        self.notes.append(msg)


class Reruns(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()

    def tearDown(self):
        self.tmp.cleanup()

    def test_the_list_names_flk_fst(self):
        self.assertEqual(flaky.load().get(FST), "FLK-FST")

    def test_a_known_flake_that_passes_its_one_rerun_is_a_note_and_counts(self):
        ctx = Ctx(self.tmp.name, {"headless-mac": (101, failed_log(266, [FST])), "headless-mac-rerun0": (0, ok_log(FST))})
        args = linux.HEADLESS + " -- --exact a::b " + FST
        self.assertFalse(ctx.cargo("headless-mac", args) == 0)
        self.assertTrue(flaky.rerun(ctx, "headless-mac", args, KNOWN))
        self.assertEqual(ctx.calls[-1], ("headless-mac-rerun0", linux.HEADLESS + " -- --exact " + FST))
        self.assertTrue(any(n.startswith("NOTE headless-mac: known flake") and "FLK-FST" in n for n in ctx.notes), ctx.notes)
        self.assertEqual(flaky.count_passed(ctx, "headless-mac"), 267)   # 266 on the FAILED line + 1 rerun

    def test_a_second_failure_is_red(self):
        ctx = Ctx(self.tmp.name, {"headless-mac": (101, failed_log(266, [FST])), "headless-mac-rerun0": (101, failed_log(0, [FST]))})
        ctx.cargo("headless-mac", linux.HEADLESS)
        self.assertFalse(flaky.rerun(ctx, "headless-mac", linux.HEADLESS, KNOWN))
        self.assertTrue(any(n.startswith("RED headless-mac: known flake") for n in ctx.notes), ctx.notes)
        self.assertEqual(flaky.count_passed(ctx, "headless-mac"), 0)    # no recovery: FAILED counts nothing

    def test_a_failure_not_on_the_list_is_not_rerun(self):
        ctx = Ctx(self.tmp.name, {"headless": (101, failed_log(3000, [FST, "x::y"]))})
        ctx.cargo("headless", "test -p rustkit-engine --features headless --lib -- --skip r1")
        self.assertFalse(flaky.rerun(ctx, "headless", "test -p rustkit-engine --features headless --lib -- --skip r1", KNOWN))
        self.assertEqual(len(ctx.calls), 1)

    def test_a_suite_stage_reruns_a_known_flake(self):
        ctx = Ctx(self.tmp.name, {"headless": (101, failed_log(3012, [FST])), "headless-rerun0": (0, ok_log(FST))})
        run = stages.suite("headless", "test -p rustkit-engine --features headless --lib -- --skip computed_read_tests::r1_cases", 60)
        self.assertTrue(run(ctx))
        self.assertEqual(ctx.calls[-1][1], "test -p rustkit-engine --features headless --lib -- --exact " + FST)
        self.assertEqual(flaky.count_passed(ctx, "headless"), 3013)


if __name__ == "__main__":
    unittest.main()
