#!/usr/bin/env python3
"""The tip gate (scripts/gate/tip.py) and what it needs of gate.py: a `tip` member and --keep-going.
No cargo, no browser. Run: python3 scripts/tests/test_gate_tip.py"""
import json
import os
import subprocess
import sys
import tempfile
import types
import unittest
import unittest.mock as mock
from pathlib import Path

GATE = Path(__file__).resolve().parents[1] / "gate"
sys.path.insert(0, str(GATE))
import config  # noqa: E402
import gate  # noqa: E402
import lanes  # noqa: E402
import runner  # noqa: E402
import stages  # noqa: E402
import tip  # noqa: E402
from store import Store  # noqa: E402

A, B, C = "a" * 40, "b" * 40, "c" * 40


def batch(day=False, wt="/nonexistent/wt"):
    return config.parse(tip.config_text(26122122, 265, A, B, C, wt, {"engine": 3801}, day))


def git(cwd, *a):
    return subprocess.run(["git", "-c", "user.email=t@example.invalid", "-c", "user.name=t", "-C", str(cwd), *a],
                          check=True, capture_output=True, text=True).stdout.strip()


class Config(unittest.TestCase):
    def test_a_tip_config_is_one_full_member_on_the_last_green_base(self):
        b = batch()
        self.assertEqual((b.number, b.previous, b.tier, b.floors), (26122122, 265, "full", {"engine": 3801}))
        self.assertTrue(b.members[0].tip)
        self.assertEqual(b.rw_set, "smoke")   # the full real-window set has its own nightly

    def test_the_day_run_leaves_out_the_campaign_and_the_board(self):
        night, day = ([n for n, _, _ in stages.stages(batch(d))] for d in (False, True))
        self.assertEqual([n for n in night if n not in day], ["campaign", "board"])


class KeepGoing(unittest.TestCase):
    def run_stages(self, d, keep_going):
        b = batch()
        b.disk_floor_gb = 0
        ctx = runner.Ctx(b, Store(Path(d) / "store"), Path(d) / "run")
        ctx.wt = Path(d)
        st, ran = ctx.state(), []
        step = gate.make_step(st, b, "9", keep_going)
        side = {"crates": [("js", "light", lambda c: ran.append("js") or False), ("net", "light", lambda c: ran.append("net") or True)]}
        return lanes.run(ctx, side, st, step), st, ran

    def test_a_red_stage_is_recorded_and_the_rest_still_run(self):
        with tempfile.TemporaryDirectory() as d:
            ok, st, ran = self.run_stages(d, True)
            self.assertEqual((ok, ran, st["red"], st["done"]), (True, ["js", "net"], ["js"], ["net"]))

    def test_without_it_a_red_stops_the_lane_as_before(self):
        with tempfile.TemporaryDirectory() as d:
            ok, st, ran = self.run_stages(d, False)
            self.assertEqual((ok, ran), (False, ["js"]))

    def test_a_red_merge_always_stops(self):
        with tempfile.TemporaryDirectory() as d:
            b = batch()
            ctx = runner.Ctx(b, Store(Path(d) / "store"), Path(d) / "run")
            self.assertFalse(gate.make_step(ctx.state(), b, "9", True)(ctx, "merge", lambda c: False))


class TipMember(unittest.TestCase):
    def merge(self, d, on_develop):
        origin, wt = Path(d) / "origin", Path(d) / "wt"
        origin.mkdir()
        git(origin, "init", "-q", "-b", "develop")
        git(origin, "commit", "-q", "--allow-empty", "-m", "base")
        base = git(origin, "rev-parse", "HEAD")
        if not on_develop:
            git(origin, "checkout", "-q", "-b", "side")
        (origin / "a").write_text("tip\n")
        git(origin, "add", "a")
        git(origin, "commit", "-q", "-m", "tip")
        head = git(origin, "rev-parse", "HEAD")
        if on_develop:   # develop moves on after the config was written
            git(origin, "commit", "-q", "--allow-empty", "-m", "later")
        git(Path(d), "clone", "-q", str(origin), str(wt))
        git(wt, "checkout", "-q", "--detach", base)
        git(wt, "config", "user.email", "t@example.invalid")
        git(wt, "config", "user.name", "t")
        run = Path(d) / "run"
        (run / "bins").mkdir(parents=True)
        (run / "parity-capture").write_bytes(b"bin")
        tree = git(wt, "rev-parse", head + "^{tree}")
        (run / "plan.json").write_text(json.dumps({"trees": {"0": tree}}))
        logs, ctx = [], types.SimpleNamespace(wt=wt, dir=run, offline=False, dry=True)
        m = config.Member(0, head)
        m.tip = True
        ctx.batch = types.SimpleNamespace(number=9, previous=8, renderer_warnings=0, base=base,
                                          base_tree=git(wt, "rev-parse", base + "^{tree}"), members=[m])
        ctx.store = types.SimpleNamespace(bank=lambda n: run)
        ctx.log = ctx.note = logs.append
        ctx.cargo = lambda *a, **k: 0

        def pcbank(c, tag):
            (run / "bins" / ("pc-" + tag)).write_bytes(b"bin")
            return True

        def no_github(pr):
            raise AssertionError("a tip member has no PR to ask GitHub about")
        with mock.patch.multiple(stages, gate0=lambda c, t: True, warn_check=lambda *a: True, pcbank=pcbank,
                                 test_builds=lambda *a: True, gh_pr=no_github):
            ok = stages.stage_merge(ctx)
        return ok, logs, git(wt, "rev-parse", "HEAD^{tree}") == tree

    def test_the_tip_is_merged_with_no_pull_request_and_gives_its_own_tree(self):
        with tempfile.TemporaryDirectory() as d:
            ok, logs, same = self.merge(d, True)
            self.assertTrue(ok and same, logs)

    def test_a_commit_that_is_not_on_develop_is_refused(self):
        with tempfile.TemporaryDirectory() as d:
            ok, logs, _ = self.merge(d, False)
            self.assertFalse(ok)
            self.assertTrue(any("not on develop" in l for l in logs), logs)


class Report(unittest.TestCase):
    def test_a_red_suite_names_its_tests_and_the_landings_that_touch_its_crate(self):
        with tempfile.TemporaryDirectory() as d:
            wt, run = Path(d) / "wt", Path(d) / "run"
            wt.mkdir()
            git(wt, "init", "-q", "-b", "develop")
            git(wt, "commit", "-q", "--allow-empty", "-m", "base")
            base = git(wt, "rev-parse", "HEAD")
            for pr, path in ((11, "crates/rustkit-net/a"), (12, "docs/b")):
                git(wt, "checkout", "-q", "-b", "p%d" % pr)
                (wt / path).parent.mkdir(parents=True, exist_ok=True)
                (wt / path).write_text("x\n")
                git(wt, "add", path)
                git(wt, "commit", "-q", "-m", "change")
                git(wt, "checkout", "-q", "develop")
                git(wt, "merge", "-q", "--no-ff", "p%d" % pr, "-m", "Merge pull request #%d from x" % pr, "-m", "title %d" % pr)
            (run / "logs").mkdir(parents=True)
            (run / "times.txt").write_text("[1] GATE START\n[2] RED js (keep going)\n[1] GATE START\n[2] RED net (keep going)\n")
            (run / "state.json").write_text(json.dumps({"red": ["net"]}))
            (run / "logs/net.log").write_text("test a::b ... FAILED\n\nfailures:\n    a::b\n\ntest result: FAILED. 1 passed; 1 failed;\n")
            info = {"number": 1, "good": 2, "base": base, "head": git(wt, "rev-parse", "HEAD"), "day": False,
                    "landings": tip.landings(wt, base, "HEAD"), "wall_s": 60}
            text = tip.report(run, wt, info, {"net": {"a::b": False}})
            self.assertIn("a::b (fails alone too)", text)
            self.assertIn("touch crates/rustkit-net: #11 title 11\n", text)
            self.assertNotIn("RED js", text)

    def test_the_floors_are_the_last_green_runs_counts(self):
        self.assertEqual(tip.counts("  count engine: 3801 (floor 3786)\n  count js: 401 (floor 401)\n"), {"engine": 3801, "js": 401})


class Queue(unittest.TestCase):
    def env(self, d):
        return mock.patch.dict(os.environ, {"GATE_QUEUE_DIR": d, "GATE_STATE_DIR": d, "HIWAVE_GATE_STORE": d + "/store"})

    def test_no_gate_is_queued_within_8_hours_of_the_last_beside_a_waiting_one_or_when_skipped(self):
        import time
        with tempfile.TemporaryDirectory() as d, self.env(d):
            (Path(d) / "done").mkdir()
            run = Path(d) / "store/runs/batch26122120"
            run.mkdir(parents=True)
            (run / "tip.json").write_text("{}")
            (run / "state.json").write_text('{"done": ["merge"], "red": ["js"]}')
            jobs = lambda: list(Path(d).glob("a-gate-tip-*.cmd"))  # noqa: E731
            tip.poll("night")
            self.assertEqual(jobs(), [])   # a RED gate counts: it answered
            old = time.time() - 9 * 3600
            os.utime(run / "tip.json", (old, old))
            skip = Path(d) / ("tip-skip-%s-night" % time.strftime("%Y%m%d"))
            skip.write_text("lanes needed")
            tip.poll("night")
            self.assertEqual(jobs(), [])
            skip.unlink()
            tip.poll("night")
            self.assertEqual(len(jobs()), 1)
            tip.poll("day")
            self.assertEqual(len(jobs()), 1)

    def test_a_run_that_stopped_before_its_merge_does_not_hold_the_next(self):
        with tempfile.TemporaryDirectory() as d, self.env(d):
            run = Path(d) / "store/runs/batch26122120"
            run.mkdir(parents=True)
            (run / "tip.json").write_text("{}")
            (run / "state.json").write_text('{"done": []}')
            self.assertIsNone(tip.too_soon(Store()))

    def test_a_slot_queues_one_gate_job_once(self):
        with tempfile.TemporaryDirectory() as d, self.env(d):
            (Path(d) / "done").mkdir()
            tip.poll("day")
            tip.poll("day")
            jobs = list(Path(d).glob("*.cmd"))
            self.assertEqual(len(jobs), 1)
            self.assertTrue(jobs[0].name.startswith("a-gate-tip-"))   # a-gate*: the lanes runner holds lane jobs for it
            self.assertIn("run --day", jobs[0].read_text())
            jobs[0].rename(Path(d) / "done" / (jobs[0].stem + ".log"))
            tip.poll("day")
            self.assertEqual(list(Path(d).glob("*.cmd")), [])

    def test_the_stress_nightly_keeps_the_name_the_laptop_trigger_looks_for(self):
        with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {"GATE_QUEUE_DIR": d}):
            (Path(d) / "done").mkdir()
            tip.poll("periodic")
            job = next(Path(d).glob("*.cmd"))
            self.assertRegex(job.name, r"^periodic-\d{4}-\d\d-\d\d-02\.cmd$")
            self.assertIn("periodic.sh nightly", job.read_text())


if __name__ == "__main__":
    unittest.main()
