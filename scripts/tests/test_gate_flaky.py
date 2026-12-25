#!/usr/bin/env python3
"""Known-flake reruns in the gate tool (scripts/gate/flaky.py): one rerun by exact name for a failure on
scripts/gate/known-flaky.txt, a NOTE when it passes, RED when it fails again or is not on the list, and
counts that add the rerun's passes.

Pure Python standard library only (script-guards CI lane). Run: python3 scripts/tests/test_gate_flaky.py
"""
import json
import sys
import tempfile
import unittest
import unittest.mock as mock
from pathlib import Path

GATE = Path(__file__).resolve().parents[1] / "gate"
sys.path.insert(0, str(GATE))
import flaky  # noqa: E402
import linux  # noqa: E402
import stages  # noqa: E402
import tip  # noqa: E402

FST = "frame_stage_timer_tests::a_frame_documents_relayout_books_each_stage_on_the_page_thread"
KNOWN = {FST: "FLK-FST"}


def failed_log(passed, failed_names):
    lines = ["test %s ... FAILED" % n for n in failed_names]
    lines.append("test result: FAILED. %d passed; %d failed; 1 ignored; 0 measured; 0 filtered out" % (passed, len(failed_names)))
    return "\n".join(lines)


def ok_log(name):
    return "test %s ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 3082 filtered out" % name


class Ctx:
    def __init__(self, root, answers, batch=150):
        self.dir, self.answers, self.calls, self.notes, self.logs = Path(root), answers, [], [], {}
        (self.dir / "logs").mkdir(parents=True, exist_ok=True)
        self.store = type("S", (), {"root": Path(root) / "store"})()
        self.batch = type("B", (), {"number": batch})()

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


def cargo_log(ok, red=(), more=""):
    """A whole `cargo test --no-fail-fast` log: one test program, its failures' own words, cargo's last word."""
    out = ["     Running unittests src/lib.rs (target/debug/deps/x-1)", "", "running %d tests" % (len(ok) + len(red))]
    out += ["test %s ... ok" % t for t in ok] + ["test %s ... FAILED" % t for t in red]
    if red:
        out += ["", "failures:", ""]
        for t in red:
            out += ["---- %s stdout ----" % t, "", "thread '%s' (77) panicked at crates/x/src/a.rs:7:5:" % t, "waited 60s for `%s`" % t,
                    "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace", ""]
        out += ["", "failures:"] + ["    " + t for t in red] + [""]
    out += ["test result: %s. %d passed; %d failed; 0 ignored; 0 measured; 9 filtered out" % ("FAILED" if red else "ok", len(ok), len(red)), ""]
    return "\n".join(out) + (more or ("error: 1 target failed:\n    `-p x --lib`\n" if red else ""))


class OnTheTip(unittest.TestCase):
    """Develop's tip: any failed test runs AGAIN_RUNS times more by itself, and only passing every time makes the suite green (owner 2026-12-24)."""
    ARGS = "test -p x --lib -- --skip slow"

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        (Path(self.tmp.name) / "store").mkdir()

    def tearDown(self):
        self.tmp.cleanup()

    def go(self, first, again, number=26122417):
        """Run the suite stage; `again`: the (rc, log) of each further run."""
        ctx = Ctx(self.tmp.name, {"s": first, **{"s-again%d" % (i + 1): a for i, a in enumerate(again)}}, number)
        ctx.batch.members = [type("M", (), {"tip": True, "head": "c" * 40})()]
        flaky.note_run(ctx.store.root, number)
        with mock.patch.object(stages, "load1", lambda: 48.2):
            return stages.suite("s", self.ARGS, 60)(ctx), ctx

    def lines(self):
        return [d for d in map(json.loads, (Path(self.tmp.name) / "store/repair-list.jsonl").read_text().splitlines()) if "test" in d]

    def test_all_pass_every_time_the_suite_is_green_and_each_is_on_the_repair_list(self):
        ok, ctx = self.go((101, cargo_log(["m::a"], ["m::b", "m::c"])), [(0, cargo_log(["m::b", "m::c"]))] * 5)
        self.assertTrue(ok)
        self.assertEqual(ctx.calls[0][1], "test -p x --lib --no-fail-fast -- --skip slow")
        self.assertEqual(ctx.calls[1:], [("s-again%d" % i, "test -p x --lib --no-fail-fast -- --exact m::b m::c") for i in range(1, 6)])
        self.assertEqual(flaky.count_passed(ctx, "s"), 3)
        self.assertFalse(flaky.suite_failed(ctx, "s"))
        self.assertEqual(self.lines()[1] | {"ts": ""}, {"run": 26122417, "ts": "", "suite": "s", "test": "m::c", "panic": "crates/x/src/a.rs:7:5: waited 60s for `m::c`",
                                                        "load": "48 at the start, 48 at the end", "commit": "c" * 40, "again": "5 of 5 passed"})
        said = [n for n in ctx.notes if n.startswith("RERUN")]
        self.assertEqual(tip.reruns(said[0]), [("s", ["m::b", "m::c"], "5", "48 at the start, 48 at the end")])

    def test_one_failure_in_the_five_runs_is_red_and_says_how_often_it_passed(self):
        good, bad = (0, cargo_log(["m::b", "m::c"])), (101, cargo_log(["m::b"], ["m::c"]))
        ok, ctx = self.go((101, cargo_log(["m::a"], ["m::b", "m::c"])), [good, good, bad, good, good])
        self.assertFalse(ok)
        self.assertEqual(self.lines(), [])
        self.assertTrue(flaky.suite_failed(ctx, "s"))
        self.assertTrue(any("still failing: m::c (passed 4 of 5)" in n for n in ctx.notes), ctx.notes)
        self.assertEqual(tip.again(ctx.dir, "s"), {"m::b": "5 of 5", "m::c": "4 of 5"})

    def test_what_the_failed_tests_do_not_explain_is_never_run_again(self):
        whole = cargo_log(["m::a"], ["m::b"])
        crash = whole.replace("error: 1 target failed:", "error: 2 targets failed:") + "    `-p x --test y`\n"
        cut = cargo_log(["m::a"], ["m::b"]).split("test result:")[0] + "error: 1 target failed:\n    `-p x --lib`\n"
        for name, text in (("does not build", "error: could not compile `x` (lib) due to 1 previous error\n"), ("no test ran", cargo_log([], more="error: 1 target failed:\n")),
                           ("another program crashed", crash), ("ended without its result", cut), ("output cut at the time limit", whole.split("error: 1")[0])):
            with self.subTest(name):
                ok, ctx = self.go((101, text), [(0, cargo_log(["m::b"]))] * 5)
                self.assertFalse(ok)
                self.assertEqual(len(ctx.calls), 1)
        ok, ctx = self.go((101, cargo_log([], ["m::t%d" % i for i in range(flaky.AGAIN_MAX + 1)])), [])
        self.assertFalse(ok)
        self.assertEqual(len(ctx.calls), 1)

    def test_an_earlier_attempts_reruns_are_forgotten_when_the_suite_starts_again(self):
        red = (101, cargo_log(["m::a"], ["m::b"]))
        _, ctx = self.go(red, [red] * 5)
        self.assertEqual(tip.again(ctx.dir, "s"), {"m::b": "0 of 5"})
        self.go((101, "error: could not compile `x`\n"), [])
        self.assertEqual(tip.again(ctx.dir, "s"), {})

    def test_a_further_run_that_crashes_or_runs_no_test_is_no_pass(self):
        good = (0, cargo_log(["m::b"]))
        for bad in ((101, cargo_log(["m::b"]) + "error: 1 target failed:\n"), (101, "error: could not compile `x`\n"), (0, cargo_log([]))):
            ok, ctx = self.go((101, cargo_log(["m::a"], ["m::b"])), [good, good, good, good, bad])
            self.assertFalse(ok)
            self.assertEqual(tip.again(ctx.dir, "s"), {"m::b": "4 of 5"})

    def test_needed_in_three_runs_in_a_row_a_person_has_to_look(self):
        red, good = (101, cargo_log(["m::a"], ["m::b"])), [(0, cargo_log(["m::b"]))] * 5
        judged = []
        for run, first in ((1, red), (2, red), (3, (0, cargo_log(["m::a", "m::b"]))), (4, red), (5, red), (6, red)):
            ok, ctx = self.go(first, good, run)
            self.assertTrue(ok)
            judged.append(any(n.startswith("NOTE-JUDGE s: m::b") for n in ctx.notes))
        self.assertEqual(judged, [False] * 5 + [True])

    def test_a_suite_that_ran_no_test_is_not_green(self):
        ok, ctx = self.go((0, cargo_log([])), [])
        self.assertFalse(ok)
        self.assertIn("RED s: NO TESTS ran", ctx.notes)
        self.assertEqual(len(ctx.calls), 1)

    def test_a_test_file_that_held_no_test_is_named_and_the_suite_is_not_green(self):
        file = "     Running tests/%s.rs (target/debug/deps/%s-1)\n\nrunning %d test\n\ntest result: ok. %d passed; 0 failed; %d ignored; 0 measured; %d filtered out; finished in 0.00s\n"
        full, gone, ignored, others = file % ("full", "full", 1, 1, 0, 0), file % ("gone", "gone", 0, 0, 0, 0), file % ("later", "later", 2, 0, 2, 0), file % ("asked", "asked", 0, 0, 0, 3)
        doc = "   Doc-tests x\n\nrunning 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n"
        red = (101, cargo_log(["m::a"], ["m::b"], more=full + gone + "error: 1 target failed:\n    `-p x --lib`\n"))
        for first, more in (((0, full + gone + doc), []), (red, [(0, cargo_log(["m::b"]))] * 5)):   # a rerun does not hide it either
            ok, ctx = self.go(first, more)
            self.assertFalse(ok)
            self.assertTrue(any(n.startswith("RED s: no test in tests/gone.rs (") for n in ctx.notes), ctx.notes)
        ok, ctx = self.go((0, full + ignored + others + doc), [])
        self.assertTrue(ok, ctx.notes)

    def test_a_batch_keeps_its_own_rule(self):
        ctx = Ctx(self.tmp.name, {"s": (101, cargo_log(["m::a"], ["m::b"]))})
        self.assertFalse(stages.suite("s", self.ARGS, 60)(ctx))
        self.assertEqual(ctx.calls, [("s", self.ARGS)])


class TalosHold(unittest.TestCase):
    """#1554 R1 HOLD (Talos) and Prometheus's nits."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()

    def tearDown(self):
        self.tmp.cleanup()

    def test_an_entry_without_a_row_id_is_refused(self):
        p = Path(self.tmp.name) / "list.txt"
        p.write_text("# c\n%s  FLK-FST\n" % FST)
        self.assertEqual(flaky.load(p), {FST: "FLK-FST"})
        for bad in ("some::test\n", "some::test  ?\n", "some::test  flk-fst\n", "some::test  FLK-FST extra\n"):
            p.write_text(bad)
            with self.assertRaises(flaky.FlakyListError):
                flaky.load(p)

    def test_a_flake_recovered_in_3_of_the_last_5_batches_is_red(self):
        args = linux.HEADLESS + " -- --exact " + FST
        for batch, want in ((150, True), (152, True), (153, True), (154, False)):
            ctx = Ctx(self.tmp.name, {"headless-mac": (101, failed_log(266, [FST])), "headless-mac-rerun0": (0, ok_log(FST))}, batch)
            ctx.cargo("headless-mac", args)
            got = flaky.rerun(ctx, "headless-mac", args, KNOWN)
            if batch == 153:
                # 150, 152, 153 = 3 of the last 5 (149..153)
                self.assertFalse(got)
                self.assertTrue(any("flaky has become failing" in n for n in ctx.notes), ctx.notes)
                continue
            if batch == 154:
                self.assertFalse(got)   # 150, 152, 153, 154 are all within 150..154
                continue
            self.assertTrue(got, ctx.notes)
        rows = (Path(self.tmp.name) / "store/flaky-recoveries.jsonl").read_text().splitlines()
        self.assertEqual(len(rows), 4)
        # far enough on, the old recoveries age out
        ctx = Ctx(self.tmp.name, {"headless-mac": (101, failed_log(266, [FST])), "headless-mac-rerun0": (0, ok_log(FST))}, 160)
        ctx.cargo("headless-mac", args)
        self.assertTrue(flaky.rerun(ctx, "headless-mac", args, KNOWN), ctx.notes)

    def test_the_r1_rerun_drops_the_r1_cases_filter(self):
        r1 = "test -p rustkit-engine --features headless --lib computed_read_tests::r1_cases"
        self.assertEqual(flaky.flags_only(r1), "test -p rustkit-engine --features headless --lib")
        self.assertEqual(flaky.flags_only(linux.HEADLESS + " -- --skip x"), linux.HEADLESS)
        ctx = Ctx(self.tmp.name, {"r1": (101, failed_log(0, [FST])), "r1-rerun0": (0, ok_log(FST))})
        ctx.cargo("r1", r1)
        self.assertTrue(flaky.rerun(ctx, "r1", r1, KNOWN))
        self.assertEqual(ctx.calls[-1][1], "test -p rustkit-engine --features headless --lib -- --exact " + FST)

    def test_a_stale_sidecar_from_an_earlier_attempt_does_not_count(self):
        ctx = Ctx(self.tmp.name, {"headless": (0, "test result: ok. 3013 passed; 0 failed; 66 ignored; 0 measured; 0 filtered out")})
        (Path(self.tmp.name) / "logs/headless.flaky.json").write_text('{"recovered": ["x"]}')
        run = stages.suite("headless", "test -p rustkit-engine --features headless --lib", 60)
        self.assertTrue(run(ctx))
        self.assertEqual(flaky.count_passed(ctx, "headless"), 3013)

    def test_two_listed_failures_where_the_second_fails_again_is_red_with_no_sidecar(self):
        known = {FST: "FLK-FST", "b::two": "FLK-TWO"}
        ctx = Ctx(self.tmp.name, {"headless-mac": (101, failed_log(265, [FST, "b::two"])),
                                  "headless-mac-rerun0": (0, ok_log(FST)), "headless-mac-rerun1": (101, failed_log(0, ["b::two"]))})
        ctx.cargo("headless-mac", linux.HEADLESS)
        self.assertFalse(flaky.rerun(ctx, "headless-mac", linux.HEADLESS, known))
        self.assertFalse((Path(self.tmp.name) / "logs/headless-mac.flaky.json").exists())
        self.assertEqual(flaky.count_passed(ctx, "headless-mac"), 0)


if __name__ == "__main__":
    unittest.main()
