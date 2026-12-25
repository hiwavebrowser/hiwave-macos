#!/usr/bin/env python3
"""Tests for tools/sg-bench: the runner's JSONL, its disk floor and its failure lines, and the table's arithmetic.
Engines here are tiny Python programs, so no engine build is needed."""
import json
import os
import pathlib
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import bench  # noqa: E402
import table  # noqa: E402

FAKE = HERE / "fake_engine_for_tests.py"


def engine_command(mode):
    return f"{sys.executable} {FAKE} {mode} {{file}}"


class Bench(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.dir = pathlib.Path(self.tmp.name)
        self.out = self.dir / "r.jsonl"
        for name in ("a.js", "empty_loop.js"):
            (self.dir / name).write_text("// workload\n")

    def run_bench(self, *extra, files=("a.js",), floor="0"):
        args = ["--out", str(self.out), "--min-free-gb", floor, *extra, *[str(self.dir / f) for f in files]]
        return bench.main(args)

    def lines(self):
        return [json.loads(l) for l in self.out.read_text().splitlines()]

    def test_one_line_per_workload_and_engine_with_a_steady_median(self):
        rc = self.run_bench("--engine", f"fast={engine_command('ok')}", "--engine", f"slow={engine_command('slow')}", files=("a.js", "empty_loop.js"))
        self.assertEqual(rc, 0)
        lines = self.lines()
        self.assertEqual(len(lines), 4)
        self.assertEqual({(l["workload"], l["engine"]) for l in lines}, {("a", "fast"), ("a", "slow"), ("empty_loop", "fast"), ("empty_loop", "slow")})
        fast = next(l for l in lines if l["workload"] == "a" and l["engine"] == "fast")
        # the fake prints 100 (load), then 10, 30, 20: steady is the median of iterations 2..N
        self.assertEqual(fast["iteration_ms"], [100.0, 10.0, 30.0, 20.0])
        self.assertEqual(fast["steady_ms"], 20.0)
        self.assertEqual(fast["iterations"], 4)
        self.assertEqual(fast["schema"], 1)
        self.assertEqual(fast["work_counters"], {"opcodes": 7})

    def test_a_single_iteration_is_its_own_steady_value(self):
        self.assertEqual(bench.steady([5.0]), 5.0)
        self.assertEqual(bench.steady([9.0, 1.0, 3.0]), 2.0)

    def test_it_refuses_below_the_disk_floor_and_writes_nothing(self):
        rc = self.run_bench("--engine", f"e={engine_command('ok')}", floor="100000000")
        self.assertEqual(rc, 3)
        self.assertFalse(self.out.exists())

    def test_a_failing_engine_is_a_line_with_an_error_and_a_nonzero_status(self):
        for mode, needle in (("crash", "boom"), ("notjson", "not JSON"), ("nokey", "iteration_ms")):
            self.out.unlink(missing_ok=True)
            rc = self.run_bench("--engine", f"e={engine_command(mode)}")
            self.assertEqual(rc, 1, mode)
            [line] = self.lines()
            self.assertIn(needle, line["error"], mode)
            self.assertNotIn("steady_ms", line, mode)

    def test_a_missing_engine_binary_is_an_error_line(self):
        rc = self.run_bench("--engine", "e=/no/such/engine {file}")
        self.assertEqual(rc, 1)
        self.assertIn("cannot run", self.lines()[0]["error"])

    def test_the_command_needs_a_name_and_an_engine(self):
        with self.assertRaises(SystemExit):
            self.run_bench("--engine", "no-equals-sign")
        with self.assertRaises(SystemExit):
            self.run_bench()

    def test_detailed_counters_and_gc_final_live_bytes_reach_jsonl(self):
        rc = self.run_bench("--engine", f"boa={engine_command('counters')}")
        self.assertEqual(rc, 0)
        [line] = self.lines()
        wc = line["work_counters"]
        self.assertEqual(wc["bytecode_ops"], 120)
        self.assertEqual(wc["calls"], 14)
        self.assertEqual(wc["opcodes"], {"Add": 40, "GetPropertyByName": 20})
        self.assertEqual(wc["ic_hits"], 17)
        self.assertEqual(wc["ic_misses"], 3)
        self.assertEqual(wc["ic_by_site"], {"GetPropertyByName": 3})
        self.assertEqual(wc["gc_allocations"], 5)
        self.assertEqual(line["load_work_counters"]["bytecode_ops"], 30)
        self.assertEqual(line["gc_final_live_bytes"], 4096)

    def test_aftermath_floor_is_150_gb(self):
        self.assertEqual(bench.AFTERMATH_MIN_FREE_GB, 150)
        self.assertEqual(bench.default_min_free_gb("aftermath"), 150)
        self.assertEqual(bench.default_min_free_gb("other-host"), bench.DEFAULT_MIN_FREE_GB)

    def test_prune_old_results_enforces_7_day_retention(self):
        import time

        self.assertEqual(bench.RETENTION_DAYS, 7)
        old = self.dir / "sg-old.jsonl"
        fresh = self.dir / "sg-fresh.jsonl"
        other = self.dir / "keep.txt"
        unrelated = self.dir / "other.jsonl"
        old.write_text("{}\n")
        fresh.write_text("{}\n")
        other.write_text("hi\n")
        unrelated.write_text("{}\n")
        past = time.time() - 8 * 86400
        os.utime(old, (past, past))
        os.utime(other, (past, past))
        os.utime(unrelated, (past, past))
        sg_out = self.dir / "sg-run.jsonl"
        sg_out.write_text("{}\n")
        os.utime(sg_out, (past, past))
        run = ["--out", str(sg_out), "--min-free-gb", "0", "--engine", f"fast={engine_command('ok')}", str(self.dir / "a.js")]
        # Elsewhere than in gate-state/sg-bench nothing goes unless it is asked for.
        self.assertEqual(bench.main(run), 0)
        self.assertTrue(old.exists())
        os.utime(sg_out, (past, past))
        self.assertEqual(bench.main(["--prune-days", "7", *run]), 0)
        self.assertFalse(old.exists())
        # The file being written to stays, however old: its first line and one of each run.
        self.assertEqual(len(sg_out.read_text().splitlines()), 3)
        self.assertTrue(fresh.exists())
        self.assertTrue(other.exists())
        self.assertTrue(unrelated.exists())


class Table(unittest.TestCase):
    def results(self, rows):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        p = pathlib.Path(d.name) / "r.jsonl"
        p.write_text("".join(json.dumps(r) + "\n" for r in rows))
        return table.load(str(p))

    def test_net_cost_above_the_empty_loop_and_the_ratio(self):
        steady = self.results([
            {"workload": "empty_loop", "engine": "boa", "steady_ms": 40.0},
            {"workload": "empty_loop", "engine": "v8", "steady_ms": 16.0},
            {"workload": "prop_read", "engine": "boa", "steady_ms": 60.0},
            {"workload": "prop_read", "engine": "v8", "steady_ms": 21.0},
        ])
        [(w, ns, ratios)] = table.table(steady, ["v8", "boa"], "v8", 2_000_000)
        self.assertEqual(w, "prop_read")
        self.assertAlmostEqual(ns["boa"], 10.0)  # (60 - 40) ms over 2M turns = 10 ns
        self.assertAlmostEqual(ns["v8"], 2.5)
        self.assertAlmostEqual(ratios["boa"], 4.0)

    def test_a_failed_run_removes_an_earlier_good_one_and_a_missing_floor_leaves_no_row_value(self):
        steady = self.results([
            {"workload": "x", "engine": "boa", "steady_ms": 5.0},
            {"workload": "x", "engine": "boa", "error": "timeout"},
        ])
        self.assertNotIn(("x", "boa"), steady)
        steady = self.results([{"workload": "x", "engine": "boa", "steady_ms": 5.0}])
        [(_, ns, ratios)] = table.table(steady, ["boa"], "boa", 1000)
        self.assertEqual(ns, {})
        self.assertEqual(ratios, {})


if __name__ == "__main__":
    unittest.main()
