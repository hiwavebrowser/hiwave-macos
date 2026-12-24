#!/usr/bin/env python3
"""The search for the merge that made a test red on develop's tip (scripts/gate/tip_search.py). A real git history, a pretended
cargo that answers from a file of the commit it stands on. Run: python3 scripts/tests/test_tip_search.py"""
import json
import os
import re
import subprocess
import sys
import tempfile
import types
import unittest
import unittest.mock as mock
from pathlib import Path

GATE = Path(__file__).resolve().parents[1] / "gate"
sys.path.insert(0, str(GATE))
import tip  # noqa: E402
import tip_search as ts  # noqa: E402
from store import Store  # noqa: E402

T, U = "m::t", "m::u"


def log(ok=(), red=()):
    out = ["running %d tests" % (len(ok) + len(red))] + ["test %s ... ok" % t for t in ok] + ["test %s ... FAILED" % t for t in red]
    return "\n".join(out + ["test result: %s. %d passed; %d failed; 0 ignored" % ("FAILED" if red else "ok", len(ok), len(red))])


class Search(unittest.TestCase):
    """Merges #1..#n on develop. Each commit's file `state` says what the pretended cargo finds there: {test: how many of its runs
    pass before one fails (99: all), "build": false, "gone": [tests]}."""

    def setUp(self):
        self.d = tempfile.TemporaryDirectory()
        self.wt, self.root = Path(self.d.name) / "wt", Path(self.d.name) / "store"
        self.wt.mkdir()
        self.git("init", "-q", "-b", "develop")
        self.calls, self.ran, self.logs = [], {}, {}

    def tearDown(self):
        self.d.cleanup()

    def git(self, *a):
        return subprocess.run(["git", "-c", "user.email=t@example.invalid", "-c", "user.name=t", "-C", str(self.wt), *a], check=True, capture_output=True, text=True).stdout.strip()

    def merges(self, *states):
        """The first is the commit the search starts from. Each further one is a merge whose branch is red by itself on the way: only first parents count."""
        shas = []
        for i, s in enumerate(states):
            if i:
                self.git("checkout", "-q", "-b", "p%d" % i)
                (self.wt / "state").write_text(json.dumps({"build": False}))
                self.git("commit", "-qam", "half way")
                (self.wt / "state").write_text(json.dumps({**s, "n": i}))
                self.git("commit", "-qam", "change")
                self.git("checkout", "-q", "develop")
                self.git("merge", "-q", "--no-ff", "p%d" % i, "-m", "Merge pull request #%d from x" % i, "-m", "title %d" % i)
            else:
                (self.wt / "state").write_text(json.dumps(s))
                self.git("add", "state")
                self.git("commit", "-qm", "base")
            shas.append(self.git("rev-parse", "HEAD"))
        return shas

    def cargo(self, name, args, timeout_s=0, env=None):
        sha = self.git("rev-parse", "HEAD")
        s = json.loads((self.wt / "state").read_text())
        self.calls.append((sha, args))
        self.logs[name] = "error: could not compile"
        if s.get("build") is False:
            return 101
        if args.endswith("--no-run"):
            return 0
        want = [t for t in args.split("--exact ")[1].split() if t not in s.get("gone", [])]
        if s.get("crash") in want:   # it takes its program with it: no other test of the run says anything
            self.logs[name] = "running %d tests\nerror: test failed, to rerun pass `-p rustkit-net --lib`" % len(want)
            return 101
        k = self.ran[sha] = self.ran.get(sha, 0) + 1
        red = [t for t in want if k > s.get(t, 99)]
        self.logs[name] = log([t for t in want if t not in red], red)
        return 101 if red else 0

    def go(self, shas, tests=(T,), runs=(), until=1e12, red=("net",), passed=0):
        """runs: {number: (commit, suites green)} of earlier tip runs."""
        n = 26122417
        for k, (at, done) in {**dict(runs), n: (shas[-1], [])}.items():
            rd = self.root / "runs" / ("batch%d" % k)
            (rd / "logs").mkdir(parents=True, exist_ok=True)
            (rd / "state.json").write_text(json.dumps({"done": done}))
            (rd / "tip.json").write_text(json.dumps({"head": at}))
        (rd / "logs/net.again.json").write_text(json.dumps({"runs": 5, "passed": {**{t: passed for t in tests}, "m::fine": 5}}))
        (self.root / "tip.json").write_text(json.dumps({"good": 265, "good_sha": shas[0]}))
        ctx = types.SimpleNamespace(wt=self.wt, dir=rd, cargo=self.cargo, logtext=lambda n: self.logs.get(n, ""), note=lambda m: None)
        return ts.search(ctx, Store(self.root), {"number": n, "red": list(red), "head": shas[-1]}, until)

    def test_it_names_the_first_merge_a_test_fails_since_each_test_its_own(self):
        shas = self.merges({}, {}, {}, {U: 0}, {U: 0}, {U: 0}, {T: 0, U: 0}, {T: 0, U: 0}, {T: 0, U: 0})
        r = self.go(shas, (T, U))["net"]
        self.assertEqual((r[T]["found"], r[U]["found"], r[T]["sha"], r[T]["good_run"]), ("#6 title 6", "#3 title 3", shas[6], 265))
        self.assertTrue(all(re.search(r"^test -p rustkit-net --no-fail-fast (--no-run|-- --exact (m::[tu] ?)+)$", a) for _, a in self.calls), self.calls[:3])
        self.assertLess(len({s for s, _ in self.calls}), len(shas))   # by halves

    def test_the_good_end_is_the_newest_run_that_had_this_suite_green_and_stands_on_this_line(self):
        shas = self.merges({}, {T: 0}, {}, {}, {T: 0}, {T: 0})
        self.git("checkout", "-q", "-b", "aside", shas[2])
        self.git("commit", "-q", "--allow-empty", "-m", "aside")
        aside = self.git("rev-parse", "HEAD")
        r = self.go(shas, runs={26122316: (aside, ["net"]), 26122313: (shas[4], ["js"]), 26122213: (shas[2], ["net"]), 26122113: (shas[1], ["net"])})["net"][T]
        self.assertEqual((r["good"], r["good_run"], r["found"]), (shas[2], 26122213, "#4 title 4"))

    def test_a_test_that_fails_now_and_then_is_still_found_and_a_merge_is_never_named_on_a_doubt(self):
        self.assertEqual(self.go(self.merges({}, {}, {}, {T: 3}, {T: 3}))["net"][T].get("found"), "#3 title 3")

    def test_the_second_try_must_say_the_same(self):
        shas = self.merges({}, {}, {}, {T: 0}, {T: 0})
        real, seen = self.cargo, []

        def once(name, args, **k):   # #3 fails the first time only
            sha = self.git("rev-parse", "HEAD")
            if sha == shas[3] and seen.count(sha) >= 1 and "--exact" in args:
                self.logs[name] = log([T])
                return 0
            seen.extend([sha] * ("--exact" in args))
            return real(name, args, **k)
        self.cargo = once
        r = self.go(shas)["net"][T]
        self.assertNotIn("found", r)
        self.assertIn("second try", r["why"])

    def test_red_where_the_suite_was_green_names_nobody(self):
        r = self.go(self.merges({T: 0}, {T: 0}, {T: 0}))["net"][T]
        self.assertEqual((r["why"], len(r["left"])), ("it fails at that commit too, where the suite was green", 2))

    def test_commits_that_do_not_build_are_passed_over_and_listed_when_nothing_else_is_left(self):
        no = {"build": False}
        self.assertEqual(self.go(self.merges({}, {}, no, {}, {T: 0}, no, {T: 0}))["net"][T]["found"], "#4 title 4")
        self.tearDown(), self.setUp()
        r = self.go(self.merges({}, {}, no, no, {T: 0}))["net"][T]
        self.assertEqual((r["why"], r["left"]), ("what lies between does not build", ["#2 title 2", "#3 title 3", "#4 title 4"]))

    def test_a_new_test_is_the_merge_that_brought_it_and_a_crash_is_a_failure(self):
        gone = {"gone": [T]}
        self.assertEqual(self.go(self.merges(gone, gone, {T: 0}, {T: 0}))["net"][T]["found"], "#2 title 2")
        self.tearDown(), self.setUp()
        self.assertEqual(self.go(self.merges({}, {}, {}, {"crash": T}, {"crash": T}))["net"][T]["found"], "#3 title 3")

    def test_a_crash_is_put_on_the_test_that_does_it_only(self):
        """#1 makes T crash its program while U is not there yet; #2 brings U, red (R2 on #2368)."""
        gone = {"gone": [U]}
        both = {"crash": T, U: 0}
        r = self.go(self.merges(gone, {**gone, "crash": T}, both, both), (T, U))["net"]
        self.assertEqual((r[T]["found"], r[U]["found"]), ("#1 title 1", "#2 title 2"))
        self.tearDown(), self.setUp()
        r = self.go(self.merges({}, {"crash": T}, {"crash": T}, {"crash": T, U: 0}), (T, U))["net"]   # U passes, beside a crash, until #3
        self.assertEqual((r[T]["found"], r[U]["found"]), ("#1 title 1", "#3 title 3"))

    def test_one_fails_with_its_result_and_another_target_crashes_the_rest_is_asked_alone(self):
        class Ctx:
            wt, dir, said = self.wt, None, iter([
                (101, log([], [T]) + "\n     Running tests/y.rs (t/y-1)\n\nrunning 1 test\nerror: 2 targets failed:\n"), (0, log([U]))])
            def cargo(s, name, args, timeout_s=0): rc, s.text = next(s.said); return rc
            def logtext(s, name): return s.text
        self.assertEqual(ts.Probe(Ctx(), "net", {T: 5, U: 5}, 1e12).fail([T, U]), [T])

    def test_a_test_that_passed_some_reruns_at_the_tip_must_pass_more_often_to_clear_a_commit(self):
        self.assertEqual([ts.runs_for(n, 5) for n in range(5)], [5, 5, 6, 10, 21])
        shas = self.merges({}, {}, {T: 12}, {T: 12}, {T: 0})   # it fails in the 13th run only: five passes would have named #4
        r = self.go(shas, passed=4)
        self.assertEqual(r["net"][T]["found"], "#2 title 2")
        self.assertEqual(ts.words(r), ["net m::t: fails only sometimes, probably since #2 title 2"])

    def test_when_the_time_is_up_it_lists_what_is_left(self):
        r = self.go(self.merges({}, {}, {T: 0}), until=0)["net"][T]
        self.assertEqual((r["why"], r["left"]), ("the time was up", ["#1 title 1", "#2 title 2"]))

    def test_a_suite_whose_failed_tests_were_not_run_again_is_not_searched(self):
        shas = self.merges({}, {T: 0})
        self.assertEqual(self.go(shas, red=("js", "test262")), {})
        self.assertEqual(self.calls, [])

    def test_main_writes_the_report_the_status_and_red_log(self):
        shas = self.merges({}, {T: 0}, {T: 0})
        self.go(shas)
        n, state = 26122417, Path(self.d.name)
        rd = self.root / "runs/batch26122417"
        info = {"number": n, "good": 265, "base": shas[0], "head": shas[-1], "day": True, "landings": [], "wall_s": 60, "result": "RED", "red": ["net"], "not_run": [], "solo": {}}
        (rd / "tip.json").write_text(json.dumps(info))
        (rd / "times.txt").write_text("[1] GATE START\n")
        posts, ctx = [], types.SimpleNamespace(wt=self.wt, dir=rd, cargo=self.cargo, logtext=lambda n: self.logs.get(n, ""), note=lambda m: None)
        with mock.patch.dict(os.environ, {"GATE_STATE_DIR": str(state), "HIWAVE_GATE_STORE": str(self.root)}), mock.patch.object(ts.config, "load", lambda p: None), \
                mock.patch.object(ts.runner, "Ctx", lambda *a: ctx), mock.patch.object(tip, "post_status", lambda *a: posts.append(a)), mock.patch.object(tip, "checkout", lambda: self.wt):
            self.assertEqual(ts.main([]), 0)
            self.assertEqual(ts.main([]), 0)   # done already
        self.assertEqual(posts, [(shas[-1], "failure", "RED: net; since #1")])
        self.assertIn("- net m::t: since #1 title 1", (state / "tip-latest.md").read_text())
        self.assertRegex((state / "red.log").read_text(), r"^\S+ \S+ TIP 26122417 net m::t: since #1 title 1\n$")

    def test_the_status_says_probably_only_where_no_test_is_sure(self):
        found = {"net": {"a": {"found": "#7 x", "sometimes": True}, "b": {"found": "#7 x"}, "c": {"found": "#9 y", "sometimes": True}, "d": {"why": "w", "left": []}}}
        self.assertEqual(ts.short(found), "since #7, probably #9")
        self.assertEqual(ts.short({"net": {"d": {"why": "w", "left": []}}}), "no merge named")

    def test_a_search_that_breaks_shows(self):
        shas = self.merges({}, {T: 0})
        self.go(shas)
        rd, state, posts = self.root / "runs/batch26122417", Path(self.d.name), []
        (rd / "tip.json").write_text(json.dumps({"number": 26122417, "good": 265, "base": shas[0], "head": shas[-1], "day": True, "landings": [], "wall_s": 60,
                                                 "result": "RED", "red": ["net"], "not_run": [], "solo": {}}))
        (rd / "times.txt").write_text("[1] GATE START\n")
        ctx = types.SimpleNamespace(wt=self.wt, dir=rd)
        with mock.patch.dict(os.environ, {"GATE_STATE_DIR": str(state), "HIWAVE_GATE_STORE": str(self.root)}), mock.patch.object(ts.config, "load", lambda p: None), \
                mock.patch.object(ts.runner, "Ctx", lambda *a: ctx), mock.patch.object(tip, "post_status", lambda *a: posts.append(a[2])), \
                mock.patch.object(tip, "checkout", lambda: self.wt), mock.patch.object(ts, "search", mock.Mock(side_effect=RuntimeError("git checkout: no"))):
            self.assertEqual(ts.main([]), 0)
        self.assertEqual(posts, ["RED: net; the search broke"])
        self.assertIn("- the search broke: RuntimeError: git checkout: no", (state / "tip-latest.md").read_text())


if __name__ == "__main__":
    unittest.main()
