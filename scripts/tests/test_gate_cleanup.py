#!/usr/bin/env python3
"""The lanes runner's cleanup after a job (scripts/gate/cleanup.py), on fake trees: what it deletes, what it trims, and
above all what it never touches. Run: python3 scripts/tests/test_gate_cleanup.py"""
import os
import subprocess
import sys
import tempfile
import time
import unittest
import unittest.mock as mock
from datetime import datetime, timedelta
from pathlib import Path

GATE = Path(__file__).resolve().parents[1] / "gate"
sys.path.insert(0, str(GATE))
import cleanup  # noqa: E402
import test_lanes_yield_to_gate as lanes_bed  # noqa: E402


class Bed(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.d = Path(self.tmp.name).resolve()
        self.a, self.q = self.d / "artifacts", self.d / "queue"
        for p in (self.a, self.q / "done", self.q / "lanes" / "running"):
            p.mkdir(parents=True)
        self.env = mock.patch.dict(os.environ, {"GATE_STATE_DIR": str(self.d), "GATE_ARTIFACT_DIR": str(self.a), "GATE_QUEUE_DIR": str(self.q),
                                                 "HIWAVE_GATE_STORE": str(self.d / "store"), "CLEANUP_ROOTS": str(self.d / "wts"), "HOME": str(self.d)})
        self.env.start()
        self.t0 = time.time() - 60

    def tearDown(self):
        self.env.stop()
        self.tmp.cleanup()

    def target(self, rel, age=0):
        t = self.a / rel
        deps = t / "debug" / "deps"
        deps.mkdir(parents=True)
        (t / "CACHEDIR.TAG").write_text("x")
        for i in range(5):
            f = deps / ("engine-%016x" % i)
            f.write_text("bin")
            os.utime(f, (1000 + i, 1000 + i))
        (deps / "engine-0000000000000000.o").write_text("o")
        (deps / "libengine-0000000000000000.rlib").write_text("lib")
        (t / ".rustc_info.json").write_text("{}")
        if age:
            for p in [*t.rglob("*"), t]:
                os.utime(p, (time.time() - age, time.time() - age))
        return t

    def age(self, t, minutes):
        for p in [*t.rglob("*"), t]:
            os.utime(p, (time.time() - minutes * 60,) * 2)

    def job(self, where, name, body):
        d = {"done": self.q / "done", "queued": self.q / "lanes", "running": self.q / "lanes/running", "serial": self.q}[where]
        (d / (name + ".cmd")).write_text("#!/bin/bash\n" + body)

    def end(self, name="mine"):
        with mock.patch.object(cleanup, "in_use", self.in_use):
            cleanup.after_job(name, self.t0)

    def sweep(self):
        with mock.patch.object(cleanup, "in_use", self.in_use), mock.patch.object(cleanup.limits, "get", lambda k: 60):
            cleanup.sweep()

    in_use = staticmethod(lambda t: None)

    def log(self):
        p = self.d / "cleanup.log"
        return p.read_text() if p.exists() else ""


VAR = "A=$GATE_ARTIFACT_DIR; T=$A/x-target\nexport CARGO_TARGET_DIR=$T CARGO_INCREMENTAL=0\ncargo test\n"


class AfterAJob(Bed):
    def test_a_job_that_ends_leaves_its_target_trimmed_for_an_hour_then_the_sweep_deletes_it(self):
        t = self.target("x-target")
        self.job("done", "mine", VAR)
        self.end()
        self.sweep()
        self.assertEqual(sorted(p.name for p in (t / "debug/deps").iterdir()),
                         ["engine-%016x" % i for i in (2, 3, 4)] + ["libengine-0000000000000000.rlib"])
        self.age(t, 61)
        self.sweep()
        self.assertRegex(self.log(), r"DELETED \d+ MB .*x-target \(idle 61 min, no job names it\)")
        self.assertEqual(list(self.a.iterdir()), [])

    def test_a_job_that_only_ran_a_built_test_still_counts_as_use(self):
        t = self.target("x-target", age=7200)
        self.job("done", "mine", VAR)
        self.end()
        self.sweep()
        self.assertTrue(t.exists())

    def test_the_sweep_never_deletes_what_a_queued_running_or_parked_job_names(self):
        t = self.target("x-target", age=7200)
        for where, name in (("running", "r"), ("queued", "q"), ("serial", "s")):
            self.job(where, name, VAR)
            self.sweep()
            self.assertTrue(is_whole(t), where)
            for f in (*self.q.glob("*.cmd"), *self.q.glob("lanes/*.cmd"), *self.q.glob("lanes/running/*.cmd")):
                f.unlink()
        (self.q / "lanes/p.cmd.parked").write_text(VAR)
        self.sweep()
        self.assertTrue(is_whole(t))
        (self.q / "lanes/p.cmd.parked").unlink()
        self.sweep()
        self.assertFalse(t.exists())

    def test_a_full_check_for_an_old_head_goes_in_the_next_sweep_unless_something_holds_it(self):
        old, live, window, closed, kept = (self.target("smk-pr%d-%s-target" % (n, s * 8)) for n, s in ((1, "a"), (2, "b"), (3, "c"), (4, "d"), (5, "e")))
        (kept / "KEEP").write_text((datetime.now() + timedelta(hours=1)).isoformat() + " why")
        stub = self.a / "smk-pr6-ffffffff-target" / "debug" / "deps"   # ended before cargo wrote either of its files
        stub.mkdir(parents=True)
        other = self.target("smk-notes-target")
        self.job("serial", "smoke3-cccccccc-w", "x --remove-after $GATE_ARTIFACT_DIR/smk-pr3-cccccccc-target\n")
        cleanup.mark_old_heads({1: "9" * 40, 2: "b" * 40, 3: "9" * 40, 5: "9" * 40})
        self.sweep()
        self.assertEqual([t.exists() for t in (old, live, window, closed, kept, stub, other)], [False, True, True, False, True, False, True])

    def last(self):
        return [l for l in (self.d / "cleanup.log").read_text().splitlines() if "] SWEEP " in l][-1].split("] ", 1)[1]

    def test_a_folder_kept_only_for_a_path_nobody_can_resolve_makes_the_sweep_warn_and_names_the_job(self):
        idle = [self.target("%s-target" % n, age=7200) for n in "abcd"]
        fresh = self.target("e-target")
        self.job("queued", "riddle", 'T=$GATE_ARTIFACT_DIR/$1-target\n')
        with mock.patch.object(cleanup, "free_gb", lambda: 500):
            self.sweep()
            self.assertTrue(all(t.exists() for t in idle + [fresh]))
            self.assertEqual(self.last(), "SWEEP WARNING (riddle.cmd holds 4 folders by a path that cannot be resolved: a-target, b-target, c-target, ..): 0 MB, 500 GB free now")
            self.assertIn("riddle.cmd holds 4 folders", cleanup.daily_line())
            self.assertNotIn("NOT WORKING", cleanup.daily_line())
            for n in "abcd":   # named for sure as well: no doubt about these
                self.job("queued", "plain-" + n, "ls %s-target\n" % n)
            self.sweep()
            self.assertTrue(self.last().startswith("SWEEP OK"), self.last())
            self.assertNotIn("riddle", cleanup.daily_line())

    def test_a_job_whose_script_has_no_known_name_stops_no_deletion_and_is_said(self):
        t = self.target("old-target", age=7200)
        self.job("queued", "odd", "bash $HOME/x/$1.sh\n")
        self.sweep()
        self.assertFalse(t.exists())
        self.assertIn("were not read: %s/x/?.sh" % self.d, self.last())

    def test_a_sweep_that_frees_nothing_with_little_space_left_warns(self):
        for free, freed, want in ((59, 0, "SWEEP WARNING (under 60 GB free and nothing to delete)"), (60, 0, "SWEEP OK"), (59, 3, "SWEEP OK")):
            with mock.patch.object(cleanup, "free_gb", lambda: free), mock.patch.object(cleanup, "sweep_targets", lambda *a: freed):
                self.sweep()
            self.assertTrue(self.last().startswith(want + ":"), self.last())

    def test_little_free_space_starts_the_sweep_before_its_hour(self):
        now, said = time.time(), []
        run = lambda cmd, **k: said.append(cmd) or mock.Mock(returncode=0)
        log = lambda minutes: (self.d / "cleanup.log").write_text("[%s] SWEEP OK: 0 MB\n[x] later\n" % time.strftime("%F %T", time.localtime(now - minutes * 60)))
        with mock.patch.object(cleanup.limits, "get", lambda k: {"DISK_SWEEP_EARLY_GB": 170}[k]), mock.patch.object(cleanup.subprocess, "run", run):
            for free, ago, want in ((170, 50, False), (169, 50, True), (169, 5, False), (169, None, True)):
                (self.d / "cleanup.log").unlink(missing_ok=True) if ago is None else log(ago)
                with mock.patch.object(cleanup, "free_gb", lambda: free):
                    self.assertEqual(cleanup.sweep_early(now), want, (free, ago))
        self.assertEqual({tuple(c) for c in said}, {("launchctl", "kickstart", "gui/%d/com.hiwave.disk-sweep" % os.getuid())})
        self.assertEqual(len(said), 2)

    def test_never_deletes_or_trims_a_running_jobs_target(self):
        t = self.target("x-target")
        self.job("done", "mine", VAR)
        self.job("running", "other", 'D="$GATE_ARTIFACT_DIR"\ncargo test --target-dir "$D/x-target"\n')
        self.end()
        self.assertTrue((t / "debug/deps/engine-0000000000000000.o").exists())
        self.assertIn("other.cmd is running on it", self.log())

    def test_a_target_in_use_is_left_alone(self):
        t = self.target("x-target")
        self.job("done", "mine", VAR)
        self.in_use = lambda t: "open in process 7"
        self.end()
        self.age(t, 90)
        self.sweep()
        self.assertTrue((t / "debug/deps/engine-0000000000000000.o").exists())

    def test_another_jobs_target_and_one_this_job_did_not_build_in_are_not_trimmed(self):
        other, old = self.target("other-target"), self.target("x-target", age=3600)
        self.job("done", "mine", VAR)
        self.end()
        self.assertTrue(all((t / "debug/deps/engine-0000000000000000.o").exists() for t in (other, old)))

    def test_a_keep_file_holds_a_target_at_most_twelve_hours(self):
        t = self.target("x-target")
        keep = t / "KEEP"
        keep.write_text("%s next job after review\n" % (datetime.now() + timedelta(days=9)).isoformat(timespec="minutes"))
        self.age(t, 90)
        os.utime(keep)
        self.sweep()
        self.assertTrue(t.exists())
        self.age(t, 13 * 60)   # asked for nine days, written 13 h ago
        self.sweep()
        self.assertFalse(t.exists())

    def test_a_standing_checkout_is_never_deleted(self):
        t = self.target("tipgate-wt/target", age=9999)
        self.sweep()
        self.assertTrue(t.exists())

    def test_a_job_queued_while_the_folder_is_being_deleted_gets_it_back(self):
        t = self.target("x-target", age=7200)
        real = cleanup.scripts

        def scripts(but=""):
            got = real(but)
            if not t.exists():   # after the rename
                got["late.cmd"] = "cargo test --target-dir %s" % t
            return got
        with mock.patch.object(cleanup, "scripts", scripts):
            self.sweep()
        self.assertTrue(is_whole(t))
        self.assertIn("named it just now", self.log())

    def test_nothing_outside_artifacts_and_nothing_through_a_symlink(self):
        out = self.d / "elsewhere"
        self.target("../elsewhere/target")
        (self.a / "x-target").symlink_to(out / "target")
        self.job("done", "mine", VAR + "cd %s\n" % out)
        self.end()
        self.assertTrue((out / "target/debug/deps").exists())
        self.assertFalse(cleanup.delete(out / "target", "x"))
        self.assertFalse(cleanup.delete(self.a / "x-target", "x"))
        self.assertTrue((out / "target/debug/deps").exists())


def is_whole(t):
    return len(list((t / "debug/deps").iterdir())) == 7


class Budget(Bed):
    def test_the_bed_never_points_at_the_real_machine(self):
        for p in (cleanup.store(), cleanup.queue(), cleanup.state_dir(), *cleanup.build_roots()):
            self.assertIn(self.d, [p.resolve(), *p.resolve().parents], p)

    def setUp(self):
        super().setUp()
        self.free = 1000

    def sweep(self, most=2, want=0, dry=False, mb=1024):
        with mock.patch.object(cleanup, "size_mb", lambda p: mb), mock.patch.object(cleanup, "in_use", self.in_use), \
                mock.patch.object(cleanup, "free_gb", lambda: self.free):
            return cleanup.sweep_targets(most, want, dry)

    def test_outside_artifacts_the_least_recently_used_go_until_the_rest_fits_and_only_after_twelve_hours(self):
        a, b, c, d = (self.target("../wts/%s/target" % n, age=h * 3600) for n, h in (("a", 40), ("b", 14), ("c", 5), ("d", 30)))
        self.assertEqual(self.sweep(most=2), 2048)
        self.assertEqual([t.exists() for t in (a, b, c, d)], [False, True, True, False])
        self.assertEqual(self.sweep(most=0), 1024)
        self.assertEqual([t.exists() for t in (b, c)], [False, True])   # 5 h: a pause in hand work

    def test_low_free_space_counts_even_within_the_budget(self):
        t = self.target("../wts/a/target", age=20 * 3600)
        self.sweep(most=99, want=200)
        self.assertTrue(t.exists())
        self.free = 150
        self.sweep(most=99, want=200)
        self.assertFalse(t.exists())
        self.assertIn("OVER BUDGET", self.log())   # nothing more to free, and it says so

    def test_a_checkout_built_into_its_own_root_is_never_a_target(self):
        for mark in (".git", "Cargo.toml"):
            t = self.target("co" + mark, age=99 * 3600)
            (t / mark).write_text("gitdir: x")
            (t / "main.rs").write_text("unpushed work")
            self.assertEqual(cleanup.targets(), [])
            self.assertFalse(cleanup.delete(t, "x"))
            self.sweep(most=0)
            self.assertTrue((t / "main.rs").exists())
        inner = self.target("co.git/target", age=99 * 3600)   # its own target folder still is one
        self.assertEqual(cleanup.targets(), [inner])

    def test_one_failure_is_logged_and_everything_else_still_runs(self):
        s = self.d / "store"
        (s / "runs/batch5/bins").mkdir(parents=True)
        (s / "tip.json").write_text('{"good": 1}')
        os.utime(s / "runs/batch5", (1000, 1000))
        bad, good = self.target("bad-target", age=7200), self.target("good-target", age=7200)
        real = cleanup.shutil.rmtree

        def rmtree(p, **k):
            if "bad-target" in str(p) or "bins" in str(p):
                if not k.get("ignore_errors"):
                    raise PermissionError(p)
                return
            real(p, **k)
        with mock.patch.object(cleanup, "in_use", lambda t: None), mock.patch.object(cleanup.shutil, "rmtree", rmtree):
            self.assertEqual(cleanup.sweep(), 1)
        self.assertFalse(good.exists())
        self.assertNotRegex(self.log(), r"DELETED \d+ MB .*bad-target")   # it is still there, renamed
        self.assertIn("bad-target could not be deleted whole", self.log())
        self.assertIn("SWEEP FAILED in 2 places", self.log())
        self.assertIn("Last sweep: SWEEP FAILED", cleanup.daily_line())
        left = [p for p in self.a.iterdir() if cleanup.LEFT.search(p.name)]
        self.assertEqual(len(left), 1)
        left[0].rename(self.a / "bad-target.deleting-999999")   # the process that did it is gone
        with mock.patch.object(cleanup, "in_use", lambda t: None):
            self.assertEqual(cleanup.sweep(), 0)
        self.assertEqual([p.name for p in self.a.iterdir()], [])
        self.assertNotIn("SWEEP FAILED", cleanup.daily_line())

    def test_a_target_its_job_removes_meanwhile_is_no_failure(self):
        t = self.target("x-target", age=7200)
        self.assertGreater(cleanup.last_used(self.a / "never-there"), time.time() - 5)   # unreadable: in use

        def gone(target):
            cleanup.shutil.rmtree(target)
        with mock.patch.object(cleanup, "in_use", gone):
            self.assertEqual(cleanup.sweep(), 0)
        self.assertFalse(t.exists())

    def test_without_its_keep_list_no_build_folder_is_touched(self):
        t = self.target("x-target", age=7200)
        with mock.patch.object(cleanup, "in_use", lambda t: None), mock.patch.object(cleanup, "kept_names", side_effect=RuntimeError("no keep list")):
            self.assertEqual(cleanup.sweep(), 1)
        self.assertTrue(is_whole(t))

    def test_the_time_limit_ends_a_sweep_inside_a_step_a_check_and_a_deletion(self):
        def slow_rmtree(p, **k):   # as the real one with ignore_errors: it swallows OSError
            try:
                time.sleep(20)
            except OSError:
                pass

        def slow_check(t):
            try:
                time.sleep(20)
            except OSError:
                return None
        for what in (mock.patch.object(cleanup, "sweep_targets", lambda *a: time.sleep(20)), mock.patch.object(cleanup, "in_use", slow_check),
                     mock.patch.multiple(cleanup, in_use=lambda t: None, shutil=mock.Mock(wraps=cleanup.shutil, rmtree=slow_rmtree))):
            (self.d / "cleanup.log").unlink(missing_ok=True)
            for n in "ab":
                self.target("%s%d-target" % (n, time.time_ns()), age=7200)
            t0 = time.time()
            with mock.patch.object(cleanup, "SWEEP_LIMIT_S", 1), what:
                self.assertEqual(cleanup.sweep(), 1)
            self.assertLess(time.time() - t0, 5)
            self.assertIn("SWEEP FAILED in 1 places (time limit)", self.log())

    def test_the_daily_line_shows_over_budget_from_the_last_sweep_only(self):
        cleanup.log("OVER BUDGET: x")
        cleanup.log("SWEEP OK: 0 MB")
        self.assertIn("OVER BUDGET: x", cleanup.daily_line())
        cleanup.log("SWEEP OK: 0 MB")
        self.assertNotIn("OVER BUDGET", cleanup.daily_line())

    def test_a_leftover_reached_through_a_link_is_not_ours(self):
        out = self.d / "elsewhere" / "x.deleting-999999"
        out.mkdir(parents=True)
        (self.a / "link").symlink_to(out.parent)
        mine = self.a / "y.deleting-999999"
        mine.mkdir()
        cleanup.sweep_leftovers(False)
        self.assertEqual((out.exists(), mine.exists()), (True, False))

    def test_the_daily_line_says_when_the_cleanup_has_stopped_working(self):
        self.assertIn("no sweep has ever finished", cleanup.daily_line())
        cleanup.log("SWEEP OK: 0 MB, 9 GB free now")
        self.assertNotIn("NOT WORKING", cleanup.daily_line())
        self.assertIn("the last good sweep was 5 h ago", cleanup.daily_line(time.time() + 5 * 3600 + 60))

    def test_never_deletes_a_running_queued_kept_fresh_or_busy_folder_however_far_over(self):
        ts = {n: self.target(n + "-target", age=9 * 3600) for n in ("run", "queued", "keep", "busy")}
        ts["fresh"] = self.target("fresh-target")
        ts["standing"] = self.target("periodic-wt/target", age=9 * 3600)
        ts["owner"] = self.target("../wts/hiwave-macos/target", age=9 * 3600)
        gone = self.target("../wts/old/target", age=13 * 3600)
        self.job("running", "r", "cargo t --target-dir $GATE_ARTIFACT_DIR/run-target\n")
        self.job("queued", "q", "T=$GATE_ARTIFACT_DIR/queued-target\n")
        (ts["keep"] / "KEEP").write_text((datetime.now() + timedelta(hours=2)).isoformat(timespec="minutes") + " x")
        self.in_use = lambda t: "process 7" if t.name == "busy-target" else None
        self.sweep(most=0)
        self.assertEqual([n for n, t in ts.items() if not t.exists()], [])
        self.assertFalse(gone.exists())

    def test_a_dry_run_deletes_nothing(self):
        t = self.target("a-target", age=7200)
        self.assertEqual(self.sweep(most=0, want=2000, dry=True), 1024)
        self.assertTrue(t.exists())
        self.assertEqual(self.log(), "")

    def test_old_gate_runs_keep_their_records_and_only_baselines_nothing_refers_to_go(self):
        s, old = self.d / "store", time.time() - 20 * 86400
        for d in ("runs", "bank", "batches"):
            (s / d).mkdir(parents=True)
        (s / "tip.json").write_text('{"good": 1}')
        (s / "batches/batch99.toml").write_text("number = 99\nprevious = 2\n")
        for n in range(1, 12):
            for f in (s / "runs" / ("batch%d" % n) / "times.txt", s / "runs" / ("batch%d" % n) / "bins" / "pc", s / "bank" / ("batch%d" % n) / "pc"):
                f.parent.mkdir(parents=True, exist_ok=True)
                f.write_text("x")
            for d in ("runs", "bank"):
                os.utime(s / d / ("batch%d" % n), (old + n, old + n))
        os.utime(s / "runs/batch11", None)
        self.job("queued", "g", "gate.py run batch3\n")
        (s / "bank/eval1").mkdir()
        cleanup.sweep_store(False)
        self.assertEqual([n for n in range(1, 12) if (s / ("runs/batch%d/bins" % n)).exists()], [1, 2, 3, 11])   # base, previous, named, new
        self.assertTrue(all((s / ("runs/batch%d/times.txt" % n)).exists() for n in range(1, 12)))
        self.assertEqual([n for n in range(1, 12) if (s / ("bank/batch%d" % n)).exists()], [1, 2, 3, 7, 8, 9, 10, 11])
        self.assertTrue((s / "bank/eval1").exists())

    def test_without_the_tip_gates_base_no_baseline_is_judged(self):
        (self.d / "store/bank/batch5").mkdir(parents=True)
        os.utime(self.d / "store/bank/batch5", (1000, 1000))
        self.assertEqual(cleanup.sweep(), 1)
        self.assertIn("FAILED gate store", self.log())
        self.assertTrue((self.d / "store/bank/batch5").exists())

    def test_old_job_logs_go_and_the_daily_line_adds_it_up(self):
        for n, a in (("old.log", 15), ("old.cmd", 15), ("new.log", 1)):
            f = self.q / "done" / n
            f.write_text("x")
            os.utime(f, (time.time() - a * 86400,) * 2)
        cleanup.sweep_logs(False)
        self.assertEqual([p.name for p in (self.q / "done").iterdir()], ["new.log"])
        cleanup.log("SWEEP OK: x")
        cleanup.log("DELETED 3072 MB /x (y)")
        cleanup.log("j: trimmed 1024 MB (3 files) from /x; kept for z")
        (self.d / "cleanup.log").write_text("[2020-01-01 00:00:00] DELETED 99999 MB /old (y)\n" + self.log())
        self.assertRegex(cleanup.daily_line(), r"^Disk: 4 GB cleaned up in 3 steps in the last day, \d+ GB free\.$")


class Names(unittest.TestCase):
    T = Path("/s/artifacts/idb-target")

    def n(self, body, target=None, **k):
        with mock.patch.dict(os.environ, {"GATE_ARTIFACT_DIR": "/s/artifacts", "GATE_STATE_DIR": "/s", "HOME": "/h"}):
            return cleanup.names(cleanup.expand(body), target or self.T, **k)

    def test_the_ways_a_job_script_writes_its_target(self):
        for body in ("A=$GATE_ARTIFACT_DIR; T=$A/idb-target\nCARGO_TARGET_DIR=$T cargo test", 'J="$GATE_ARTIFACT_DIR/idb"\nx --target "$J-target"',
                     "A=${GATE_ARTIFACT_DIR}\nT=${A}/idb-target; cargo t", "T=/S/Artifacts/idb-target", "A=${NOPE:-/s/artifacts}\ncd $A/idb-target"):
            self.assertTrue(self.n(body, sure=True), body)
        self.assertTrue(self.n("A=$GATE_ARTIFACT_DIR\ncd $A/x-wt && cargo test", Path("/s/artifacts/x-wt/target"), sure=True))
        self.assertTrue(self.n("T=/s/artifacts/a-target\nT=/s/artifacts/idb-target\nuse $T", sure=True))

    def test_another_folder_that_starts_the_same_is_not_it(self):
        self.assertFalse(self.n("T=/s/artifacts/idb-target2; T2=/s/artifacts/idb"))
        self.assertFalse(self.n("echo nothing"))

    def test_a_script_that_cannot_be_read_for_sure_names_it_but_is_not_blamed_for_it(self):
        for body in ("T=$(mktemp -d)$X\nexport CARGO_TARGET_DIR=$UNKNOWN\n", 'cargo t --target-dir "$1/idb-target"', "ls idb-target"):
            self.assertTrue(self.n(body), body)
            self.assertFalse(self.n(body, sure=True), body)

    def test_a_loop_names_only_the_folders_its_words_give(self):
        """One waiting job with `$d-target` in a loop held every build folder for three days."""
        loop = 'A=$GATE_ARTIFACT_DIR\n[ -d x ] || for d in memw idb; do seed "$A/$d-target" "$A/new-target" && break; done\n'
        self.assertTrue(self.n(loop))
        self.assertTrue(self.n(loop, Path("/s/artifacts/memw-target")))
        self.assertFalse(self.n(loop, Path("/s/artifacts/sec-target")))
        self.assertTrue(self.n("for t in /s/artifacts/idb-target /x; do du $t; done"))

    def test_a_loop_over_a_list_held_in_a_variable_names_each_of_its_words(self):
        for body in ('L="idb memw"\nfor d in $L; do', "L='memw idb'; for d in x ${L}; do", 'for d in "idb" \'memw\'; do'):
            for n in ("idb", "memw"):
                self.assertEqual(self.n(body + " rm $GATE_ARTIFACT_DIR/$d-target; done", Path("/s/artifacts/%s-target" % n)), "path", (body, n))
            self.assertFalse(self.n(body + " rm $GATE_ARTIFACT_DIR/$d-target; done", Path("/s/artifacts/sec-target")), body)

    def test_a_list_that_grows_or_goes_over_several_lines_counts_as_not_known(self):
        for lines in ('L="idb"\nL+=" memw"', 'L="idb\nmemw"', "L='idb\nmemw'"):
            for n in ("idb", "memw"):
                self.assertTrue(self.n(lines + "\nfor d in $L; do rm $GATE_ARTIFACT_DIR/$d-target; done", Path("/s/artifacts/%s-target" % n)), (lines, n))
        for lines in ("L=$(cat /s/list)", "L=x$(cat /s/list)", 'L="$(cat /s/list)"', "L=`cat /s/list`"):   # what a command prints
            body = lines + "\nfor d in $L; do rm $GATE_ARTIFACT_DIR/$d-target; done"
            self.assertEqual(self.n(body, Path("/s/artifacts/xidb-target")), "guess", lines)
        self.assertFalse(self.n('L=""\nM=\nfor d in $L $M x; do rm $GATE_ARTIFACT_DIR/$d-target; done'))

    def test_a_name_made_from_a_loop_on_the_same_line_is_known(self):
        body = "A=$GATE_ARTIFACT_DIR; for d in idb memw; do T=$A/$d-target; cargo b --target-dir $T; done"
        self.assertEqual([self.n(body, Path("/s/artifacts/%s-target" % n)) for n in ("idb", "memw", "sec")], ["path", "path", ""])

    def test_a_path_that_goes_up_again_is_the_same_path(self):
        for body in ("X=/s/a/b\nrm $X/../../artifacts/idb-target", "X=/s/a\nrm $X/../artifacts/$1-target", "cd $X/../artifacts/$1-target", "rm /s/$1/../artifacts/$1-target"):
            self.assertTrue(self.n(body), body)

    def test_a_loop_over_what_only_the_shell_knows_names_all_it_could_give(self):
        for words in ("$(ls /x)", "`ls`", "*", "i*", '"$@"', "{a,idb}", "a \\", " ".join("w%d" % i for i in range(13))):
            self.assertTrue(self.n("for d in %s; do rm -rf $GATE_ARTIFACT_DIR/$d-target; done" % words), words)
        self.assertFalse(self.n("for d in *; do rm -rf $GATE_ARTIFACT_DIR/$d-target; done", Path("/s/artifacts/x-wt/target")))

    def test_a_script_the_job_loads_or_runs_is_read_too(self):
        """viz-dev names its folder only through `ME=..; . viz-lib.sh`, whose function gets the name as an argument."""
        with tempfile.TemporaryDirectory() as d:
            lib = Path(d) / "lib.sh"
            lib.write_text('A=$GATE_ARTIFACT_DIR\nchain() { C=$1; T=$A/viz-target-$C; export CARGO_TARGET_DIR=$T; }\n. %s/more.sh\n' % d)
            (Path(d) / "more.sh").write_text(". %s\nB=$A/$WHO-target\n" % lib)   # they load each other: read once
            for how in ("WHO=idb; . %s\nchain dev" % lib, 'D=%s; WHO=idb; bash "$D/lib.sh" x' % d):
                self.assertTrue(self.n(how, Path("/s/artifacts/viz-target-dev")), how)
                self.assertTrue(self.n(how), how)
                self.assertFalse(self.n(how, Path("/s/artifacts/sec-target")), how)
            self.assertFalse(self.n("# . %s\n" % lib, Path("/s/artifacts/viz-target-dev")))
            self.assertFalse(self.n(". %s/none.sh\n" % d))
            cleanup.UNREAD.clear()
            self.assertTrue(self.n("bash %s/$1.sh\nls idb-target\n" % d))   # a name only the shell knows: said, and no error
            with mock.patch.object(cleanup, "MOST_BYTES", 5):
                self.assertFalse(self.n(". %s\n" % lib))
            self.assertEqual(cleanup.UNREAD, {"%s/?.sh" % d, str(lib)})

    def test_an_unknown_ending_holds_only_what_begins_as_it_does(self):
        """`CARGO_TARGET_DIR=$D/tp-$RANDOM` ends in nothing known: every path ends in that."""
        body = "D=$GATE_ARTIFACT_DIR/scc\nCARGO_TARGET_DIR=$D/tp-$RANDOM cargo test"
        self.assertFalse(self.n(body))
        self.assertTrue(self.n(body, Path("/s/artifacts/scc/tp-123")))
        self.assertTrue(self.n("CARGO_TARGET_DIR=$GATE_ARTIFACT_DIR/$1 cargo test"))


class InUse(Bed):
    def answers(self, ps="", ls="", ps_rc=0):
        """in_use() with these answers from ps and lsof (None: the tool is not installed or says nothing)."""
        pad = "p1\nn/dev/null\n" * 20   # a real lsof always lists something

        def run(cmd, **k):
            if cmd[0] == "ps":
                return mock.Mock(returncode=ps_rc, stdout=ps)
            return mock.Mock(returncode=1, stdout="" if ls is None else pad + ls)
        with mock.patch.object(cleanup.subprocess, "run", run):
            return cleanup.in_use(self.a / "x-target")

    def test_what_ps_and_lsof_say_decides(self):
        t = self.a / "x-target"
        self.assertIsNone(self.answers(ps="  70 cargo test CARGO_TARGET_DIR=%s2\n" % t, ls="p71\nn%s-old/a\n" % t))
        self.assertEqual(self.answers(ps="  70 cargo test CARGO_TARGET_DIR=%s\n" % str(t).upper()), "process 70")
        self.assertEqual(self.answers(ls="p71\nn%s/debug/deps/a\n" % t), "open in process 71")
        self.assertIsNone(self.answers(ps="%d python cleanup.py %s\n" % (os.getpid(), t)))   # itself

    def test_a_check_that_fails_means_in_use(self):
        self.assertIn("failed", self.answers(ls=None))
        self.assertIn("failed", self.answers(ps_rc=1))
        with mock.patch.object(cleanup.subprocess, "run", side_effect=FileNotFoundError("lsof")):
            self.assertIn("failed", cleanup.in_use(self.a / "x-target"))

    @unittest.skipUnless(sys.platform == "darwin", "the runner's machine is a Mac: ps -E and lsof answer differently, or are missing, elsewhere")
    def test_a_live_process_or_an_open_file_protects_a_target(self):
        t = self.target("x-target")
        self.assertIsNone(cleanup.in_use(t))
        for cmd, env in (([sys.executable, "-c", "import time;print(1,flush=True);time.sleep(30)"], {"CARGO_TARGET_DIR": str(t)}),   # macOS hides the environment of its own binaries (sleep, bash)
                         ([sys.executable, "-c", "import sys,time;f=open(sys.stdin.readline().strip());print(1,flush=True);time.sleep(30)"], {})):
            p = subprocess.Popen(cmd, env={**os.environ, **env}, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
            try:
                if not env:
                    p.stdin.write(str(t / "CACHEDIR.TAG") + "\n")
                    p.stdin.flush()
                p.stdout.readline()
                self.assertIn(str(p.pid), cleanup.in_use(t) or "")
            finally:
                p.kill()
                p.communicate()


@unittest.skipUnless(lanes_bed.has_loadavg(), "aftermath_lanes.sh reads vm.loadavg (macOS)")
class Runner(lanes_bed.LanesYieldToGate):
    def run_job(self, extra):
        self.env.update(extra)
        body = ('T=$GATE_ARTIFACT_DIR/r-target; mkdir -p $T/debug/deps; echo x > $T/CACHEDIR.TAG; echo {} > $T/.rustc_info.json\n'
                'echo o > $T/debug/deps/a.o; exit 3\n')
        (self.queue / "lanes" / "r.cmd").write_text(body)
        self.start()
        self.assertTrue(self.started(30), self.lanes_log())
        t, end = self.tmp / "state/artifacts/r-target", time.time() + 20
        while (t / "debug/deps/a.o").exists() and time.time() < end:
            time.sleep(0.3)
        return (t / "debug/deps/a.o").exists(), t.exists()

    def test_a_failed_jobs_target_is_trimmed_by_the_runner_and_kept(self):
        self.assertEqual(self.run_job({}), (False, True), self.lanes_log())
        self.assertIn("r: trimmed", (self.tmp / "state/cleanup.log").read_text())


for _n in [n for n in dir(lanes_bed.LanesYieldToGate) if n.startswith("test_")]:
    setattr(Runner, _n, None)   # only the bed is reused, not its tests

if __name__ == "__main__":
    unittest.main()
