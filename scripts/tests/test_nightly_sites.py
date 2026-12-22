#!/usr/bin/env python3
"""scripts/gate/nightly_sites.py: which sites a night takes, what counts as loaded, WORSE by last night's binary, and
the one-page report. No network, no browser. Run: python3 scripts/tests/test_nightly_sites.py"""
import json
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


class Loads(unittest.TestCase):
    def capture(self, res, code=0, frac=0.5):
        with tempfile.TemporaryDirectory() as d, mock.patch.object(ns.board, "run_json", lambda *a, **k: (res, "exit -11, no JSON" if res is None else None, code)), \
                mock.patch.object(ns.board, "non_background_fraction", lambda p: frac):
            (Path(d) / "f.ppm").write_bytes(b"x")
            return ns.hiwave(Path("bin"), "https://a.example/", Path(d), CHROME)

    def test_a_drawn_page_loads_and_a_blank_one_does_not(self):
        self.assertTrue(self.capture({"status": "ok"})["loads"])
        self.assertIn("blank", self.capture({"status": "ok"}, frac=0.0)["cause"])

    def test_a_drawn_error_page_is_not_a_load(self):
        r = self.capture({"status": "ok", "event_summary": {"requests": {"document": {"4xx": 1}}}})
        self.assertEqual((r["loads"], r["cause"]), (False, "refused: the site answered HiWave with HTTP 4xx"))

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

    def test_a_second_try_that_loads_is_a_load_marked_flaky(self):
        rec, calls = self.run_site([BAD, OK])
        self.assertEqual((rec["hiwave"]["loads"], rec["hiwave"]["flaky"], calls), (True, True, ["new", "new"]))


class Report(unittest.TestCase):
    def test_the_counts_are_against_the_sites_chrome_loads(self):
        sites = [{"rank": 1, "site": "a.example", "chrome": True, "hiwave": {**OK, "readable": True}},
                 {"rank": 2, "site": "b.example", "chrome": True, "hiwave": BAD, "previous": True},
                 {"rank": 3, "site": "c.example", "chrome": False, "hiwave": BAD}]
        tk = [{"id": "t", "hiwave": {"pass": False}, "chrome": {"pass": True}, "note": "n"}]
        text = ns.report("2026-12-21", sites, tk, {"t": True}, {"part": 1, "bin": "b", "prev": "p", "min": 3})
        self.assertIn("of the 2 of 3 Chrome loads tonight | 1 (50%) | 2 |", text)
        self.assertIn("| worse than last night | 1 sites, 1 tasks |", text)
        self.assertIn("- 2 b.example: blank; no error logged", text)
        self.assertNotIn("c.example", text)

    def test_the_baseline_is_the_first_full_pass_and_does_not_move(self):
        with tempfile.TemporaryDirectory() as d:
            h = Path(d) / "history.jsonl"
            row = lambda part, n, full=True: json.dumps({"date": "2026-12-%02d" % n, "part": part, "full": full, "sites": 100, "chrome": 80, "hiwave": 60, "crashes": 0})  # noqa: E731
            h.write_text("\n".join([row(9, 10, False)] + [row(k, 11 + k) for k in range(9)]) + "\n")   # a trial does not count
            self.assertIn("9 of 10 parts", ns.baseline_line(Path(d)))
            with open(h, "a") as f:
                f.write(row(9, 20) + "\n")
            want = "Baseline (first full pass, 2026-12-11 to 2026-12-20): HiWave 600 of the 800 sites Chrome loads."
            self.assertEqual(ns.baseline_line(Path(d)), want)
            with open(h, "a") as f:
                f.write(row(0, 21).replace("60", "79") + "\n")
            self.assertEqual(ns.baseline_line(Path(d)), want)


if __name__ == "__main__":
    unittest.main()
