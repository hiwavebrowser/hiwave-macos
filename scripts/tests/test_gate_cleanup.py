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
        self.env = mock.patch.dict(os.environ, {"GATE_STATE_DIR": str(self.d), "GATE_ARTIFACT_DIR": str(self.a), "GATE_QUEUE_DIR": str(self.q)})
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
