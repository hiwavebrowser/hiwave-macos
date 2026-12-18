"""scripts/gate/replay_requests.py: request diffs between replay arms are judged against base-vs-base variance.

Runs in the batch gate's scripts stage (scripts/tests/test_*.py).
"""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts" / "gate"))
import replay_requests as rr  # noqa: E402

HAR = {"log": {"entries": [
    {"request": {"method": "POST", "url": "https://k.example.test/collect"}, "response": {"status": 200, "content": {"text": ""}}},
    {"request": {"method": "POST", "url": "https://k.example.test/collect"}, "response": {"status": 204, "content": {"text": ""}}},
    {"request": {"method": "GET", "url": "https://example.test/"}, "response": {"status": 200, "content": {"text": "x"}}},
    {"request": {"method": "GET", "url": "https://example.test/a.js"}, "response": {"status": 200, "content": {"text": "y"}}},
    {"request": {"method": "GET", "url": "https://t.example.test/c.gif"}, "response": {"status": 302, "content": {"text": ""}}},
]}}


def req(url, method="GET", referer="https://example.test/"):
    return {"method": method, "url": url, "headers": {"Referer": referer, "Sec-Fetch-Site": "same-origin"}}


PAGE = [req("https://example.test/", referer=None), req("https://example.test/a.js")]


def beacon(ts):
    return req("https://log.example.test/beacon?ts=%d" % ts, method="POST")


class Rows(unittest.TestCase):
    def test_status_comes_from_the_recording_and_unrecorded_requests_are_misses(self):
        rows = rr.rows_for_arm(PAGE + [req("https://t.example.test/c.gif"), beacon(1)], HAR)
        self.assertEqual([r[2] for r in rows], [200, 200, 302, "MISS"])

    def test_a_miss_is_keyed_without_its_query(self):
        a = rr.rows_for_arm([beacon(1)], HAR)
        b = rr.rows_for_arm([beacon(2)], HAR)
        self.assertEqual(a, b)
        self.assertEqual(a[0][1], "MISS-KEY https://log.example.test/beacon")

    def test_a_referer_change_makes_a_different_row(self):
        a = rr.rows_for_arm([req("https://example.test/a.js")], HAR)
        b = rr.rows_for_arm([req("https://example.test/a.js", referer="https://other.test/")], HAR)
        self.assertNotEqual(a, b)


class Judge(unittest.TestCase):
    def arms(self, **logs):
        return {k: rr.rows_for_arm(v, HAR) for k, v in logs.items()}

    def test_same_requests_in_another_order_pass(self):
        ok, lines = rr.judge(self.arms(base1=PAGE, base2=PAGE[::-1], head1=PAGE))
        self.assertTrue(ok, lines)

    def test_more_repeats_of_a_beacon_the_base_runs_also_vary_on_pass(self):
        ok, lines = rr.judge(self.arms(base1=PAGE + [beacon(1)] * 3, base2=PAGE + [beacon(2)], head1=PAGE + [beacon(3)] * 2))
        self.assertTrue(ok, lines)

    def test_a_request_no_base_run_made_is_beyond_base_variance(self):
        ok, lines = rr.judge(self.arms(base1=PAGE, base2=PAGE, head1=PAGE + [req("https://t.example.test/c.gif")]))
        self.assertFalse(ok)
        self.assertIn("BEYOND base variance", "\n".join(lines))

    def test_an_extra_repeat_served_the_recordings_next_entry_is_within(self):
        collect = req("https://k.example.test/collect", method="POST")
        ok, lines = rr.judge(self.arms(base1=PAGE + [collect], base2=PAGE + [collect], head1=PAGE + [collect, collect]))
        self.assertTrue(ok, lines)

    def test_a_different_status_on_the_same_repeat_is_beyond(self):
        arms = self.arms(base1=PAGE, base2=PAGE, head1=PAGE)
        arms["head1"] = [r[:2] + (404,) + r[3:] if r[1] == "https://example.test/a.js" else r for r in arms["head1"]]
        ok, lines = rr.judge(arms)
        self.assertFalse(ok, lines)

    def test_a_request_every_base_run_made_that_the_head_did_not_is_beyond(self):
        ok, lines = rr.judge(self.arms(base1=PAGE, base2=PAGE, head1=PAGE[:1]))
        self.assertFalse(ok)

    def test_base_runs_differing_from_each_other_never_fail_the_verdict(self):
        ok, lines = rr.judge(self.arms(base1=PAGE, base2=PAGE + [beacon(1)]))
        self.assertTrue(ok, lines)


class Cli(unittest.TestCase):
    def test_exit_status_and_verdict_line(self):
        import gzip
        with tempfile.TemporaryDirectory() as t:
            store, run = Path(t) / "store", Path(t) / "store" / "runs" / "batch9"
            (store / "har" / "site" / "batch9").mkdir(parents=True)
            with gzip.open(store / "har" / "site" / "batch9" / "rustkit.har.gz", "wt") as f:
                json.dump(HAR, f)
            for arm, log in (("base1", PAGE), ("base2", PAGE), ("head1", PAGE + [req("https://t.example.test/c.gif")])):
                d = run / "replay" / "site" / arm
                d.mkdir(parents=True)
                (d / "requests.jsonl").write_text("".join(json.dumps(r) + "\n" for r in log))
            p = subprocess.run([sys.executable, str(ROOT / "scripts/gate/replay_requests.py"), "--store", str(store),
                                "--run-dir", str(run), "site"], capture_output=True, text=True, timeout=60)
            self.assertEqual(p.returncode, 1, p.stdout + p.stderr)
            self.assertIn("REQUESTS BEYOND BASE VARIANCE", p.stdout)


if __name__ == "__main__":
    unittest.main()
