#!/usr/bin/env python3
"""scripts/gate/nightly_sites.py: which sites a night takes, what counts as loaded, WORSE by last night's binary, and
the one-page report. No network, no browser. Run: python3 scripts/tests/test_nightly_sites.py"""
import json
import subprocess
import sys
import tempfile
import unittest
import unittest.mock as mock
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "gate"))
import nightly_sites as ns  # noqa: E402

CHROME = {"loads": True, "why": "", "fraction": 0.5, "words": set()}
OK = {"loads": True, "status": "ok", "exit": 0, "s": 1}
BAD = {"loads": False, "status": "ok", "exit": 0, "s": 1, "cause": "blank; no error logged"}


class Rotation(unittest.TestCase):
    def test_ten_nights_cover_the_list_once_with_popular_and_rare_sites_each_night(self):
        rows = [(r, "s%d.example" % r) for r in range(1, 1001)]
        nights = [ns.tonight(rows, k) for k in range(10)]
        self.assertEqual({len(n) for n in nights}, {100})
        self.assertEqual(sorted(r for n in nights for r in n), rows)
        self.assertTrue(all(n[0][0] <= 10 and n[-1][0] > 990 for n in nights))


def har(body, status=200, url="https://a.example/"):
    return json.dumps({"log": {"entries": [{"request": {"url": url, "method": "GET", "headers": []},
                                            "response": {"status": status, "headers": [], "content": {"mimeType": "text/html", "text": body}}}]}})


class Loads(unittest.TestCase):
    def capture(self, res, code=0, frac=0.5, text="", body="<p>hi</p>", scripts=(), chrome=CHROME):
        def run_json(cmd, **_):
            self.cmd = cmd
            return res, "exit -11, no JSON" if res is None else None, code
        with tempfile.TemporaryDirectory() as d, mock.patch.object(ns.board, "run_json", run_json), \
                mock.patch.object(ns.board, "non_background_fraction", lambda p: frac), \
                mock.patch.object(ns.board, "rustkit_viewport_text", lambda *a: text):
            for f in ("f.ppm", "dl.json"):
                (Path(d) / f).write_bytes(b"x")
            (Path(d) / "h.har").write_text(har(body))
            (Path(d) / "scripts.json").write_text(json.dumps({"scripts": list(scripts)}))
            return ns.hiwave(Path("bin"), "https://a.example/", Path(d), chrome)

    def test_a_capture_runs_with_the_apps_settings(self):
        self.capture({"status": "ok"})
        for flag in ("--post-load-live", "--interrupt-scripts", "--shield"):
            self.assertIn(flag, self.cmd)
        self.assertEqual(self.cmd[self.cmd.index("--script-budget-ms") + 1], str(ns.board.app_budget_ms()))

    def test_refused_scripts_are_counted_and_the_page_is_scored_all_the_same(self):
        ran, cut = {"outcome": "ran", "detail": None}, {"outcome": "over_budget", "detail": None}
        large = {"outcome": "skipped", "detail": "too large to run inside the script budget"}
        chrome = {**CHROME, "words": {"hello"}}
        whole = self.capture({"status": "ok"}, text="hello", scripts=[ran, {"outcome": "skipped", "detail": "nomodule"}], chrome=chrome)
        self.assertEqual((whole["refused"], whole["readable"]), (0, True))
        part = self.capture({"status": "ok"}, text="hello", scripts=[ran, cut, large], chrome=chrome)
        self.assertEqual((part["loads"], part["refused"], part["readable"]), (True, 2, True))

    def test_a_drawn_page_loads_and_a_blank_one_does_not(self):
        self.assertTrue(self.capture({"status": "ok"})["loads"])
        self.assertIn("blank", self.capture({"status": "ok"}, frac=0.0)["cause"])

    def test_a_drawn_error_page_is_blocked_not_a_load(self):
        r = self.capture({"status": "ok", "event_summary": {"requests": {"document": {"4xx": 1}}}})
        self.assertEqual((r["loads"], r["blocked"], r["cause"]), (False, True, "blocked: the site answered HiWave with HTTP 4xx"))

    def test_a_challenge_page_with_http_200_is_blocked(self):
        ok = {"status": "ok", "event_summary": {"requests": {"document": {"2xx": 1}}}}
        for text, body in (("Just a moment...", "<title>Just a moment...</title>"), ("", '<script src="https://geo.captcha-delivery.com/c.js"></script>'),
                           ("Verify you are human", "<p>x</p>"), ("Your browser is not supported", "browser is not supported")):
            r = self.capture(ok, text=text, body=body)
            self.assertEqual((r["loads"], r["blocked"]), (False, True), text or body)

    def test_a_whole_page_that_carries_a_vendors_script_loads(self):
        ok = {"status": "ok"}
        self.assertTrue(self.capture(ok, text="word " * 80, body="<script src=/x/awswaf.js></script>")["loads"])
        self.assertTrue(self.capture(ok, text="Search", body="a.src='/cdn-cgi/challenge-platform/scripts/jsd/main.js'")["loads"])

    def test_chrome_on_a_challenge_page_is_no_reference(self):
        def cap(url, png, txt, *a, har_path=None):
            png.write_bytes(b"x")
            txt.write_text(json.dumps({"text": "Checking your browser"}))
            har_path.write_text(har("<p>x</p>"))
            return {"status": "ok", "http_status": 200}
        with tempfile.TemporaryDirectory() as d, mock.patch.object(ns.board, "chrome_capture", cap), mock.patch.object(ns.board, "oracle_fraction", lambda p: 0.5):
            self.assertFalse(ns.chrome_load("https://a.example/", Path(d))["loads"])

    def test_a_process_that_dies_and_a_panic_are_crashes(self):
        self.assertEqual(self.capture(None, -11)["status"], "crash")
        self.assertEqual(self.capture({"status": "error", "error": "worker thread panicked"})["status"], "crash")

    def test_the_cause_is_the_first_script_that_threw(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "s.json"
            p.write_text(json.dumps({"scripts": [{"outcome": "ran", "detail": None}, {"outcome": "threw", "detail": "x is not a function at https://a.example/k?t=1"},
                                                 {"outcome": "threw", "detail": "later"}]}))
            self.assertEqual(ns.cause({"status": "ok"}, p, "blank"), "blank; first script error: x is not a function at <url>")


class Worse(unittest.TestCase):
    def run_site(self, answers, prev=Path("prev")):
        calls = []

        def hw(binary, url, d, ch):
            calls.append(str(binary))
            return dict(answers[len(calls) - 1])
        with mock.patch.object(ns, "chrome_load", lambda *a: CHROME), mock.patch.object(ns, "hiwave", hw):
            return ns.measure(1, "a.example", Path("new"), prev, Path("/nonexistent")), calls

    def test_two_misses_are_checked_with_last_nights_binary(self):
        rec, calls = self.run_site([BAD, BAD, OK])
        self.assertEqual((calls, rec["previous"]), (["new", "new", "prev"], True))

    def test_a_second_try_that_loads_is_a_load_and_its_first_crash_still_counts(self):
        rec, calls = self.run_site([{**BAD, "status": "crash", "cause": "CRASH: exit -11"}, OK])
        self.assertNotIn("refused", self.run_site([{**BAD, "refused": 3}, OK])[0]["hiwave"])   # the number is that of the page that is scored
        self.assertEqual((rec["hiwave"]["loads"], rec["hiwave"]["flaky"], rec["crashes"]), (True, True, ["CRASH: exit -11"]))


    def test_missing_words_are_checked_with_the_earlier_binary_and_then_once_more(self):
        short, whole = {**OK, "words": 0.4, "readable": False}, {**OK, "words": 1.0, "readable": True}
        for answers, called, new in (([short, short], ["new", "prev"], False), ([short, whole, short], ["new", "prev", "new"], True),
                                     ([short, whole, whole], ["new", "prev", "new"], False)):
            rec, calls = self.run_site(answers)
            self.assertEqual((calls, ns.new_break(rec), ns.differs(rec)), (called, new, "first screen has 40% of Chrome's words"))
        self.assertIsNone(ns.new_break(self.run_site([short], prev=None)[0]))
        self.assertEqual(self.run_site([whole])[1], ["new"])

    def test_an_earlier_binary_that_lost_scripts_gives_no_answer_unless_it_did_well(self):
        short, whole = {**OK, "words": 0.4, "readable": False}, {**OK, "words": 1.0, "readable": True}
        for answers, want in (([short, {**short, "refused": 9}], None), ([short, {**whole, "refused": 9}, short], True), ([BAD, BAD, {**BAD, "refused": 9}], None),
                              ([BAD, BAD, {**OK, "refused": 9}], True), ([BAD, BAD, BAD], False)):
            self.assertIs(ns.new_break(self.run_site(answers)[0]), want)


class Differs(unittest.TestCase):
    def test_a_site_differs_only_where_chrome_loads_it(self):
        self.assertIsNone(ns.differs({"chrome": False, "hiwave": BAD}))
        self.assertIsNone(ns.differs({"skipped": "time limit"}))
        self.assertIsNone(ns.new_break({"chrome": False, "hiwave": BAD}))
        self.assertIsNone(ns.new_break({"skipped": "time limit"}))
        self.assertIs(ns.new_break({"chrome": True, "hiwave": {**OK, "readable": True}}), False)
        self.assertIsNone(ns.differs({"chrome": True, "hiwave": {**OK, "readable": True}}))
        self.assertEqual(ns.differs({"chrome": True, "hiwave": BAD}), "does not load")
        self.assertEqual(ns.differs({"chrome": True, "hiwave": {**OK, "readable": True, "refused": 3}}), "3 scripts refused")
        self.assertEqual(ns.differs({"chrome": True, "hiwave": OK}), "words not measured")   # Chrome has none to compare with
        self.assertIsNone(ns.new_break({"chrome": True, "hiwave": OK}))

    def test_the_gates_own_sites_are_known(self):
        gate = ns.gate_domains()
        for site, want in (("wikipedia.org", True), ("www.apple.com", True), ("a.example", False)):
            self.assertEqual(ns.base_domain(site) in gate, want)

    def test_the_report_names_a_new_break_the_gate_cannot_see(self):
        row = {"rank": 1, "site": "a.example", "chrome": True, "crashes": [], "in_gate": False, "words_worse": True, "hiwave": {**OK, "words": 0.4, "readable": False}}
        text = ns.report("2026-12-21", [row], [], Report.INFO)
        self.assertIn("- a.example: first screen has 40% of Chrome's words (not one of the tip gate's sites)", text)
        self.assertIn("## Sites that load without much of Chrome's first screen\n\n- 1 a.example: first screen has 40%", text)


class RefusedAlone(unittest.TestCase):
    """A site that lost scripts while several ran at once is loaded once more, alone, and that load counts."""

    def settle(self, first, answer, late=False):
        rec = {"rank": 1, "site": "a.example", "chrome": True, "crashes": [], "hiwave": first, "reference": CHROME}
        clean = {"rank": 2, "site": "b.example", "chrome": True, "crashes": [], "hiwave": dict(OK)}
        calls = []

        def hw(binary, url, d, ch):
            calls.append(url)
            if isinstance(answer, Exception):
                raise answer
            return dict(answer)
        with tempfile.TemporaryDirectory() as d, mock.patch.object(ns, "hiwave", hw), mock.patch.object(ns, "ALONE_MIN", -1 if late else 10):
            ns.settle_refused([rec, clean, {"rank": 3, "site": "c.example", "skipped": "time limit"}], Path("b"), Path(d))
        json.dumps([rec, clean])   # what write() does; the reference holds a set
        return rec, calls

    def text(self, rec):
        return ns.report("2026-12-21", [rec], [], Report.INFO)

    def test_measure_hands_over_only_a_site_that_lost_scripts(self):
        for refused, want in ((0, False), (4, True)):
            with mock.patch.object(ns, "chrome_load", lambda *a: CHROME), mock.patch.object(ns, "hiwave", lambda *a: {**OK, "refused": refused}):
                self.assertEqual("reference" in ns.measure(1, "a.example", Path("b"), None, Path("/nonexistent")), want)

    def test_none_refused_alone_is_no_loss_and_is_said(self):
        rec, calls = self.settle({**OK, "refused": 209}, {**OK, "refused": 0})
        self.assertEqual((calls, rec["hiwave"]["refused"]), (["https://a.example/"], 0))
        text = self.text(rec)
        self.assertIn("| sites with scripts refused in the app's own limit | 0 |", text)
        self.assertIn("none alone (not a loss): a.example (209).", text)

    def test_refused_alone_too_is_a_loss_with_the_second_number_and_the_load(self):
        rec, _ = self.settle({**OK, "refused": 209}, {**OK, "refused": 17})
        self.assertIn("- 1 a.example: 17 scripts (alone, at machine load %s; 209 in parallel)" % rec["machine_load"], self.text(rec))
        self.assertIn("The limit is real time (15 s a load)", self.text(rec))

    def test_a_site_whose_second_load_gave_nothing_keeps_the_first_number_and_says_so(self):
        for answer, late, why in ((OK, True, "time limit"), (OSError("x"), False, "harness error OSError"), ({**BAD, "refused": 0}, False, "did not load")):
            rec, _ = self.settle({**OK, "refused": 5}, answer, late)
            self.assertIn("- 1 a.example: 5 scripts (in parallel only; the load alone gave no number: %s)" % why, self.text(rec))
            self.assertTrue(rec["hiwave"]["loads"])

    def test_a_miss_that_loads_alone_is_a_load_and_a_crash_alone_counts(self):
        rec, _ = self.settle({**BAD, "refused": 5}, {**OK, "refused": 0})
        self.assertEqual((rec["hiwave"]["loads"], rec["hiwave"]["flaky"]), (True, True))
        rec, _ = self.settle({**OK, "refused": 5}, {**BAD, "refused": 0, "status": "crash", "cause": "CRASH: exit -11"})
        self.assertEqual(rec["crashes"], ["CRASH: exit -11"])

    def test_an_earlier_miss_stays_named(self):
        rec, _ = self.settle({**OK, "refused": 5, "flaky": True, "first_cause": "blank"}, {**OK, "refused": 0})
        self.assertEqual((rec["hiwave"]["flaky"], rec["hiwave"]["first_cause"]), (True, "blank"))


class Bounds(unittest.TestCase):
    def one(self, deadline=9e12, free=500):
        with tempfile.TemporaryDirectory() as d, mock.patch.object(ns, "measure", side_effect=subprocess.TimeoutExpired("x", 1)), \
                mock.patch.object(ns.shutil, "disk_usage", lambda p: mock.Mock(free=free << 30)):
            return ns.measure_safe(1, "a.example", Path("b"), None, Path(d), deadline)

    def test_a_site_that_breaks_the_harness_costs_only_itself(self):
        self.assertEqual(self.one()["error"], "TimeoutExpired")

    def test_no_site_starts_past_the_time_limit_or_under_the_disk_floor(self):
        self.assertEqual(self.one(deadline=0)["skipped"], "time limit")
        self.assertIn("disk", self.one(free=10)["skipped"])


class TasksNeverTouchALiveSite(unittest.TestCase):
    def go(self, holds, run):
        with tempfile.TemporaryDirectory() as d, mock.patch.object(ns, "offline_holds", lambda: holds), mock.patch.object(ns.subprocess, "run", run):
            (Path(d) / "hars").mkdir()
            return ns.tasks(Path("b"), None, Path(d) / "hars", Path(d))

    def test_every_task_command_is_a_replay_inside_the_offline_sandbox(self):
        calls = []
        self.go(True, lambda cmd, **k: calls.append(cmd))
        self.assertTrue(calls)
        for c in calls:
            self.assertEqual(c[:3], ns.OFFLINE)
            self.assertIn("replay", c)
            self.assertNotIn("record", c)
        self.assertNotIn('"record"', Path(ns.__file__).read_text())

    def test_no_task_runs_when_the_sandbox_cannot_be_shown_to_hold(self):
        def never(*a, **k):
            raise AssertionError("a task ran")
        self.assertEqual(self.go(False, never)[0], [])

    def test_a_task_timeout_gives_no_rows_not_an_exception(self):
        rows, why = self.go(True, mock.Mock(side_effect=subprocess.TimeoutExpired("x", 1)))
        self.assertEqual(rows, [])
        self.assertIn("no result", why)


class Report(unittest.TestCase):
    INFO = {"part": 1, "bin": "b", "prev": "p", "min": 3, "tasks_why": ""}

    def test_the_counts_are_against_the_sites_chrome_loads(self):
        rows = [{"rank": 1, "site": "a.example", "chrome": True, "crashes": [], "hiwave": {**OK, "readable": True}},
                {"rank": 2, "site": "b.example", "chrome": True, "crashes": [], "hiwave": BAD, "previous": True},
                {"rank": 3, "site": "c.example", "chrome": False, "crashes": [], "hiwave": BAD},
                {"rank": 4, "site": "d.example", "skipped": "time limit"}]
        tk = [{"id": "t", "hiwave": {"pass": False}, "chrome": {"pass": True}, "note": "n", "previous": True}]
        text = ns.report("2026-12-21", rows, tk, self.INFO)
        self.assertIn("of the 2 of 3 Chrome loads tonight | 1 (50%) | 2 |", text)
        self.assertIn("| worse than last night's binary | 1 sites, 1 tasks |", text)
        self.assertIn("- 2 b.example: blank; no error logged", text)
        self.assertIn("**Not measured: 1 sites** (d.example: time limit)", text)
        self.assertNotIn("c.example", text)
        self.assertIn("| sites with scripts refused in the app's own limit | 0 |", text)
        self.assertNotIn("## Scripts refused", text)
        self.assertIn("The tasks run with a capture's own settings, not the app's.", text)

    def test_refused_scripts_are_a_loss_and_the_site_stays_in_every_count(self):
        alone = {"alone": "counted", "machine_load": 3.1, "refused_in_parallel": 210, "chrome": True, "crashes": []}
        rows = [{"rank": 1, "site": "a.example", "hiwave": {**OK, "readable": True, "refused": 17}, **alone},
                {"rank": 2, "site": "b.example", "hiwave": {**BAD, "refused": 209}, **alone}]
        text = ns.report("2026-12-21", rows, [], self.INFO)
        for line in ("| sites with scripts refused in the app's own limit | 2 |", "of the 2 of 2 Chrome loads tonight | 1 (50%) | 2 |", "Chrome's words | 1 of 1 |",
                     "- 2 b.example: 209 scripts (alone, at machine load 3.1; 210 in parallel), and it did not load\n- 1 a.example: 17 scripts (alone", "- 2 b.example: blank; no error logged"):
            self.assertIn(line, text)

    def test_the_baseline_is_the_first_full_pass_and_does_not_move(self):
        with tempfile.TemporaryDirectory() as d:
            h = Path(d) / "history.jsonl"
            row = lambda part, n, full=True, settings="app": json.dumps({"settings": settings, "date": "2026-12-%02d" % n, "part": part, "full": full, "sites": 100, "chrome": 80, "hiwave": 60, "crashes": 0})  # noqa: E731
            h.write_text("\n".join([row(9, 9, settings=None), row(9, 10, False)] + [row(k, 11 + k) for k in range(9)]) + "\n")   # a trial does not count
            self.assertIn("9 of 10 parts", ns.baseline_line(Path(d)))
            with open(h, "a") as f:
                f.write(row(9, 20) + "\n")
            want = "Sites measured with the app's settings since 2026-12-10; a jump from the nights before is the settings, not the browser. " \
                "Baseline (first full pass, 2026-12-11 to 2026-12-20): HiWave 600 of the 800 sites Chrome loads."
            self.assertEqual(ns.baseline_line(Path(d)), want)
            with open(h, "a") as f:
                f.write(row(0, 21).replace("60", "79") + "\n")
            self.assertEqual(ns.baseline_line(Path(d)), want)
            # The baseline from before the app's settings stays readable, and says that it is not to be compared.
            old = json.dumps({"nights": ["2026-12-01", "2026-12-08"], "sites": 1000, "chrome": 790, "hiwave": 500, "crashes": 0})
            (Path(d) / "baseline.json").write_text(old)
            self.assertIn("Earlier baseline, other settings, not comparable (2026-12-01 to 2026-12-08): HiWave 500 of the 790 sites Chrome loads. "
                          "Baseline (first full pass, 2026-12-11", ns.baseline_line(Path(d)))
            self.assertEqual((Path(d) / "baseline.json").read_text(), old)


if __name__ == "__main__":
    unittest.main()
