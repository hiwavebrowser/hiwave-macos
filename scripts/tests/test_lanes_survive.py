#!/usr/bin/env python3
"""The lanes runner (scripts/gate/aftermath_lanes.sh) as launchd runs it: one at a time, back after a crash or a reboot, no
exit code lost; a running smoke's shards first; no job started without disk. Throwaway queues, small shell jobs.
Every wait has a limit and no pipe is shared with a runner. Run: python3 scripts/tests/test_lanes_survive.py"""
import os
import plistlib
import shutil
import signal
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

GATE = Path(__file__).resolve().parents[1] / "gate"
LANES = GATE / "aftermath_lanes.sh"
SHARD = "smoke2142-dfd663d5-7b1827b0-rustkit-engine-s1"


def has_loadavg():
    try:
        return subprocess.run(["sysctl", "-n", "vm.loadavg"], capture_output=True, timeout=10).returncode == 0
    except FileNotFoundError:
        return False


@unittest.skipUnless(has_loadavg(), "aftermath_lanes.sh reads vm.loadavg and kern.boottime (macOS)")
class Bed(unittest.TestCase):
    lanes = "1"

    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="lanes_survive_")).resolve()
        self.state, self.q = self.tmp / "state", self.tmp / "state/queue"
        self.run_, self.done = self.q / "lanes/running", self.q / "done"
        self.run_.mkdir(parents=True)
        self.done.mkdir()
        self.order = self.tmp / "order"
        env = {k: v for k, v in os.environ.items() if not k.startswith(("GATE_", "AFTERMATH_", "DISK_"))}
        self.env = {**env, "HOME": str(self.tmp), "GATE_STATE_DIR": str(self.state), "GATE_LEGACY_QUEUE_LINK": "", "GATE_BUSY_DIR": str(self.tmp / "share"),
                    "AFTERMATH_LANES": self.lanes, "AFTERMATH_LANES_LOAD": "100000", "AFTERMATH_LANES_CLEANUP": "0", "ONE_INSTANCE_SETTLE_S": "0.2", "ORDER": str(self.order)}
        self.limits(LANES_START_GAP_S=0, DISK_BUILD_MIN_GB=0, DISK_SHARD_MIN_GB=0, LANES_BUILDS_MAX=9, LANES_FULL_SOON_MIN=0)
        self.ps = []

    def tearDown(self):
        for p in self.ps:
            if p.poll() is None:
                p.kill()
                p.wait(10)
        for f in self.run_.glob("*.pid"):   # jobs of ours that a killed runner left
            try:
                pid = int(f.read_text().split()[1])
                if pid != os.getpid():   # two tests write their own as "someone else's", and the runner may be stopped before it removes the file
                    os.kill(pid, signal.SIGTERM)
            except (OSError, ValueError, IndexError):
                pass
        shutil.rmtree(self.tmp, ignore_errors=True)

    def limits(self, **kv):
        self.lim = {**getattr(self, "lim", {"LANES_START_GAP_S": 0}), **kv}
        (self.state / "limits.env").write_text("".join("%s=%d\n" % i for i in self.lim.items()))

    def start(self):
        err = open(self.tmp / ("err%d" % len(self.ps)), "w")
        p = subprocess.Popen(["bash", str(LANES)], env=self.env, cwd=str(self.tmp), stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=err)
        err.close()
        self.ps.append(p)
        return p

    def job(self, name, body="", age=0):
        f = self.q / "lanes" / (name + ".cmd")
        f.write_text('echo %s >> "$ORDER"\n%s\n' % (name, body))
        t = time.time() - age
        os.utime(f, (t, t))

    def log(self):
        p = self.q / "lanes/lanes.log"
        return p.read_text() if p.exists() else ""

    def until(self, what, secs=30):
        end = time.time() + secs
        while time.time() < end:
            if what():
                return True
            time.sleep(0.1)
        self.fail("timed out; lanes.log:\n%s" % self.log())

    def exit_of(self, name):
        p = self.done / (name + ".log")
        last = p.read_text().splitlines()[-1:] if p.exists() else []
        return last[0].split()[1] if last and last[0].startswith("EXIT") else None


class Order(Bed):
    def test_a_smokes_shards_go_before_every_older_job(self):
        self.job("old", age=500)
        self.job("older", age=900)
        self.job("smoke2142-dfd663d5-w-look-alike", age=950)
        self.job(SHARD)
        self.start()
        self.until(lambda: self.order.exists() and len(self.order.read_text().split()) == 4, 60)
        self.assertEqual(self.order.read_text().split(), [SHARD, "smoke2142-dfd663d5-w-look-alike", "older", "old"])

    def test_no_job_starts_without_disk_a_shard_needs_less_and_both_keep_their_place(self):
        self.limits(DISK_BUILD_MIN_GB=10 ** 7, DISK_SHARD_MIN_GB=0)
        self.job("build", age=100)
        self.job(SHARD)
        self.start()
        self.until(lambda: self.exit_of(SHARD) == "0")
        self.until(lambda: "holding: disk" in self.log())
        self.assertTrue((self.q / "lanes/build.cmd").exists())
        self.limits(DISK_BUILD_MIN_GB=0)   # no restart needed
        self.until(lambda: self.exit_of("build") == "0")


class Many(Bed):
    lanes = "8"
    HOLD = 'until [ -e "$GO" ]; do sleep 0.1; done'

    def setUp(self):
        super().setUp()
        self.go = self.tmp / "go"
        self.env["GO"] = str(self.go)

    def running(self):
        return sorted(f.stem for f in self.run_.glob("*.pid"))

    def starts(self):
        """{job: when the runner started it}, from its log"""
        rows = [l for l in self.log().splitlines() if "] run " in l]
        return {l.split("] run ")[1].split()[0]: time.mktime(time.strptime(l[1:20], "%Y-%m-%d %H:%M:%S")) for l in rows}


class OneAtATime(Many):
    def test_jobs_start_a_gap_apart_and_a_running_checks_shard_does_not_wait(self):
        self.limits(LANES_START_GAP_S=12)
        for i, n in enumerate(("a", "b", "c")):
            self.job(n, self.HOLD, age=100 - i)
        self.start()
        self.until(lambda: self.running() == ["a"])
        self.job(SHARD, self.HOLD)
        self.until(lambda: SHARD in self.running(), 11)
        self.assertEqual(self.running(), sorted(["a", SHARD]))
        self.until(lambda: len(self.starts()) == 4, 60)   # from the log: a job's pid file comes a moment before its line
        t = self.starts()
        self.assertLess(t[SHARD] - t["a"], 12)
        self.assertGreaterEqual(t["b"] - t["a"], 12)
        self.assertGreaterEqual(t["c"] - t["b"], 12)
        self.go.write_text("")

    def test_a_wrong_line_in_the_machines_limits_is_logged_once(self):
        self.limits(LANES_TYPO=1)
        self.start()
        self.until(lambda: "LANES_TYPO" in self.log())
        time.sleep(11)   # two more looks
        self.assertEqual(self.log().count("LANES_TYPO"), 1)

    def test_the_gap_holds_across_a_restart_of_the_runner(self):
        self.limits(LANES_START_GAP_S=600)
        self.job("a", self.HOLD, age=9)
        self.job("b", self.HOLD)
        first = self.start()
        self.until(lambda: self.running() == ["a"])
        first.send_signal(signal.SIGTERM)
        first.wait(20)
        self.start()
        self.until(lambda: "adopted a" in self.log() and self.log().rstrip().endswith("the last job started less than 600 s ago"))
        self.assertEqual(self.running(), ["a"])
        self.go.write_text("")

    def test_so_many_full_checks_run_at_once_and_other_jobs_go_past_them(self):
        self.limits(LANES_FULL_CHECKS_MAX=2)
        full = ["smk-pr%d-aaaaaaaa" % i for i in (1, 2, 3)]
        for i, n in enumerate(full):
            self.job(n, 'until [ -e "$GO.%d" ] || [ -e "$GO" ]; do sleep 0.1; done' % i, age=100 - i)
        self.job("other", self.HOLD)
        self.job(SHARD, self.HOLD)
        first = self.start()
        want = sorted([*full[:2], "other", SHARD])
        self.until(lambda: self.running() == want)
        self.until(lambda: "holding: 2 full checks run" in self.log())
        first.send_signal(signal.SIGTERM)   # adopted ones count too
        first.wait(20)
        self.start()
        self.until(lambda: "adopted other" in self.log())
        time.sleep(6)
        self.assertEqual(self.running(), want)
        (self.tmp / "go.0").write_text("")   # one ends: the next may start
        self.until(lambda: full[2] in self.running())
        self.go.write_text("")


class OneBuild(Many):
    """At most one full check and one worker job that builds; a job that says it builds nothing keeps its slot (owner 2026-12-24)."""
    NO = "# no-build: replays only"

    def held(self, name):
        return (self.q / "lanes" / (name + ".cmd")).exists()

    def test_one_full_check_and_one_worker_build_and_the_rest_that_builds_nothing(self):
        self.lim = {}
        self.limits(LANES_START_GAP_S=0, DISK_BUILD_MIN_GB=0, DISK_SHARD_MIN_GB=0)   # the repository's own two numbers
        own = 'until [ -e "$GO.%s" ] || [ -e "$GO" ]; do sleep 0.1; done'
        order = [("smk-g12a-aaaaaaaa", ""), ("through-a-script", "true ./build.sh"), ("smk-pr2-aaaaaaaa", ""), ("second-build", "true cargo test"),
                 ("claims-too-much", self.NO + "\ntrue cargo test"), ("also", "# no-builder\n# no-rerun"), ("replay", self.NO + "\n# cargo is not used\nPATH=$HOME/.cargo/bin:$PATH")]
        for i, (n, body) in enumerate(order):
            self.job(n, "%s\n%s" % (body, own % n), age=900 - i)
        self.job("smokeg12a-dfd663d5-7b1827b0-rustkit-engine-s1", self.HOLD)
        first = self.start()
        want = sorted(["smk-g12a-aaaaaaaa", "smokeg12a-dfd663d5-7b1827b0-rustkit-engine-s1", "through-a-script", "replay"])
        self.until(lambda: self.running() == want)
        self.until(lambda: "holding: 1 full checks run, 1 worker builds run" in self.log())
        first.send_signal(signal.SIGTERM)   # a restarted runner counts the ones it finds
        first.wait(20)
        self.start()
        self.until(lambda: "adopted through-a-script" in self.log())
        time.sleep(6)
        self.assertEqual(self.running(), want)
        for done, now in (("through-a-script", "second-build"), ("second-build", "claims-too-much"), ("claims-too-much", "also")):   # file order
            Path("%s.%s" % (self.go, done)).write_text("")
            self.until(lambda: now in self.running())
            self.assertEqual([n for n in self.running() if n in ("through-a-script", "second-build", "claims-too-much", "also")], [now])
            self.assertTrue(self.held("smk-pr2-aaaaaaaa"))   # a free build slot is not for a full check
        Path("%s.smk-g12a-aaaaaaaa" % self.go).write_text("")
        self.until(lambda: "smk-pr2-aaaaaaaa" in self.running())
        self.assertIn("also", self.running())
        self.go.write_text("")
        self.until(lambda: not self.running() and not list((self.q / "lanes").glob("*.cmd")))

    def test_the_machines_file_changes_the_number_without_a_restart(self):
        self.limits(LANES_BUILDS_MAX=1)
        for i, n in enumerate(("a", "b", "c")):
            self.job(n, self.HOLD, age=100 - i)
        self.start()
        self.until(lambda: "holding: 1 worker builds run" in self.log())
        self.assertEqual(self.running(), ["a"])
        self.limits(LANES_BUILDS_MAX=2)
        self.until(lambda: self.running() == ["a", "b"])
        time.sleep(6)
        self.assertEqual(self.running(), ["a", "b"])
        self.go.write_text("")

    OWN = 'until [ -e "$GO.%s" ] || [ -e "$GO" ]; do sleep 0.1; done'

    def test_two_builds_run_at_once_but_one_beside_a_full_check_or_shortly_before_a_fixed_run(self):
        self.limits(LANES_BUILDS_MAX=2)
        for i, n in enumerate(("a", "b", "c", "d")):
            self.job(n, self.OWN % n, age=100 - i)
        self.start()
        self.until(lambda: "holding: 2 worker builds run" in self.log())
        self.assertEqual(self.running(), ["a", "b"])
        self.job("smk-pr2-aaaaaaaa", self.OWN % "smk")
        self.until(lambda: "holding: 1 worker builds run" in self.log())
        self.assertEqual(self.running(), ["a", "b"])   # the check waits until one build is left
        Path("%s.a" % self.go).write_text("")
        self.until(lambda: self.running() == ["b", "smk-pr2-aaaaaaaa"])
        time.sleep(6)
        self.assertEqual(self.running(), ["b", "smk-pr2-aaaaaaaa"])
        self.limits(LANES_FULL_SOON_MIN=1440)   # some fixed run always comes within a day
        Path("%s.smk" % self.go).write_text("")
        self.until(lambda: self.running() == ["b"])
        time.sleep(6)
        self.assertEqual(self.running(), ["b"])
        self.limits(LANES_FULL_SOON_MIN=0)
        self.until(lambda: self.running() == ["b", "c"])
        self.go.write_text("")

    def test_two_jobs_never_have_the_same_shared_build_folder(self):
        self.limits(LANES_BUILDS_MAX=3)
        def shared(kind):
            return 'true . "$HOME/repos/gate-tools/scripts/gate/shared_build.sh" %s\n' % kind
        self.job("e1", self.NO + "\n" + shared("engine") + self.OWN % "e1", age=90)   # it only measures: the folder is still its own
        self.job("e2", shared("engine") + self.HOLD, age=80)
        self.job("a1", shared("app") + self.HOLD, age=70)
        self.job("a2", shared("app") + self.HOLD, age=60)
        self.job("says", "# not shared_build.sh engine\n" + self.HOLD, age=50)
        self.start()
        self.until(lambda: self.running() == ["a1", "e1", "says"])
        self.until(lambda: "holding: no waiting job may run beside those that run" in self.log())
        time.sleep(6)
        self.assertEqual(self.running(), ["a1", "e1", "says"])
        Path("%s.e1" % self.go).write_text("")
        self.until(lambda: self.running() == ["a1", "e2", "says"])
        self.go.write_text("")


class Quiet(Bed):
    """quiet.sh in a serial job: the lanes start nothing while it waits for its load and while it runs."""
    def serial(self, body, load, first="", **env):
        (self.tmp / "share").mkdir(exist_ok=True)
        (self.tmp / "bin").mkdir(exist_ok=True)
        self.load = self.tmp / "load"
        self.load.write_text(load)
        fake = self.tmp / "bin/sysctl"
        fake.write_text('#!/bin/bash\necho "{ $(cat "%s") 1.00 1.00 }"\n' % self.load)
        fake.chmod(0o755)
        cmd = self.tmp / "video.cmd"
        cmd.write_text(first + '. "%s" %s\n' % (GATE / "quiet.sh", body))
        out = open(self.tmp / "video.log", "w")
        p = subprocess.Popen(["bash", str(cmd)], stdin=subprocess.DEVNULL, stdout=out, stderr=out,
                             env={**self.env, "PATH": "%s:%s" % (fake.parent, os.environ["PATH"]), "QUIET_POLL_S": "0.3", **env})
        out.close()
        self.ps.append(p)
        self.mark = self.tmp / "share/gate.smoke"
        return p

    def said(self):
        return (self.tmp / "video.log").read_text()

    def test_no_lane_job_starts_while_it_waits_or_runs_and_it_waits_for_its_load(self):
        done = self.tmp / "video-done"
        p = self.serial('10\necho video-runs\nuntil [ -e "%s" ]; do sleep 0.1; done; exit 7' % done, "55.10")
        self.until(self.mark.exists)
        self.job("build")
        self.job(SHARD)
        self.start()
        self.until(lambda: "a job that needs a quiet machine" in self.log())
        self.assertNotIn("video-runs", self.said())
        self.load.write_text("9.90")
        self.until(lambda: "video-runs" in self.said())
        time.sleep(6)   # more than one look of the runner
        self.assertFalse(self.order.exists())
        done.write_text("")
        self.assertEqual(p.wait(20), 7)   # the job's own exit code
        self.assertFalse(self.mark.exists())
        self.until(lambda: self.order.exists() and len(self.order.read_text().split()) == 2)

    def test_a_strict_job_runs_and_prints_the_load_at_both_ends(self):
        p = self.serial('10\necho video-runs\necho 42.00 > "%s"' % (self.tmp / "load"), "1.00", first="set -euo pipefail\n")
        self.assertEqual(p.wait(20), 0, self.said())
        self.assertRegex(self.said(), r"(?s)quiet: load 1\.00, waited.*video-runs.*quiet: load 42\.00 at the end")
        self.assertFalse(self.mark.exists())

    def test_a_load_that_stays_high_is_not_run_and_lets_the_queue_go_on(self):
        p = self.serial("10\necho video-runs", "10.00", QUIET_MAX_S="2")
        self.assertEqual(p.wait(20), 75)
        self.assertIn("wanted < 10: not run", self.said())
        self.assertNotIn("video-runs", self.said())
        self.assertFalse(self.mark.exists())

    def test_it_goes_after_another_exclusive_window_and_takes_over_a_dead_ones_mark(self):
        other = subprocess.Popen(["sleep", "60"])
        self.ps.append(other)
        (self.tmp / "share").mkdir()
        (self.tmp / "share/gate.smoke").write_text("smoke-rw #1 since now pid %d\n" % other.pid)
        p = self.serial("10\necho video-runs", "1.00")
        time.sleep(2)
        self.assertNotIn("video-runs", self.said())
        self.assertIn("pid %d" % other.pid, self.mark.read_text())
        other.kill()
        other.wait(10)
        self.assertEqual(p.wait(20), 0)
        self.assertIn("video-runs", self.said())

    def test_a_stopped_job_takes_its_mark_down_and_a_missing_number_is_refused(self):
        p = self.serial("10", "55.00")
        self.until(self.mark.exists)
        p.send_signal(signal.SIGTERM)
        self.assertEqual(p.wait(20), 143)
        self.assertFalse(self.mark.exists())
        self.assertEqual(self.serial("low", "1.00").wait(20), 2)


class Survive(Bed):
    def test_a_second_runner_refuses_and_takes_over_when_the_first_is_gone(self):
        first = self.start()
        self.until(lambda: "lanes start pid %d" % first.pid in self.log())
        second = self.start()
        self.assertEqual(second.wait(20), 75)
        self.assertNotIn("pid %d" % second.pid, self.log())
        self.assertIsNone(first.poll())
        first.kill()   # a crash: the lock stays behind
        first.wait(10)
        third = self.start()
        self.until(lambda: "lanes start pid %d" % third.pid in self.log())
        third.send_signal(signal.SIGTERM)
        self.assertEqual(third.wait(20), 0)
        self.assertFalse(os.path.lexists(self.q / "lanes.lock"))

    def test_a_lock_or_log_that_names_another_program_stops_nobody(self):
        other = subprocess.Popen(["sleep", "60"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.ps.append(other)
        os.symlink(str(other.pid), self.q / "lanes.lock")
        (self.q / "lanes/lanes.log").write_text("[2026-12-22 15:00:00] lanes start pid %d slots 9\n" % other.pid)
        p = self.start()
        self.until(lambda: "lanes start pid %d" % p.pid in self.log())

    def test_a_runner_from_before_the_lock_counts(self):
        old = self.tmp / "old" / LANES.name
        old.parent.mkdir()
        old.write_text("sleep 60\nexit 0\n")
        legacy = subprocess.Popen(["bash", str(old)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
        self.addCleanup(lambda: os.killpg(legacy.pid, signal.SIGKILL))
        self.ps.append(legacy)
        (self.q / "lanes/lanes.log").write_text("[2026-12-23 18:51:30] lanes start pid %d slots 10\n" % legacy.pid)
        self.assertEqual(self.start().wait(20), 75)

    def test_of_six_started_at_once_on_a_stale_lock_one_runs(self):
        os.symlink("999999", self.q / "lanes.lock")
        ps = [self.start() for _ in range(6)]
        # the five may be gone while the one that got the lock still settles (ONE_INSTANCE_SETTLE_S): it logs its start after that
        self.until(lambda: sum(p.poll() == 75 for p in ps) == 5 and "lanes start pid" in self.log())
        self.assertEqual(self.log().count("lanes start pid"), 1)

    def test_a_job_that_outlives_its_runner_keeps_its_exit_code(self):
        go = self.tmp / "go"
        self.job("long", 'until [ -e "%s" ]; do sleep 0.2; done; exit 7' % go)
        first = self.start()
        self.until(self.order.exists)
        self.until(lambda: (self.run_ / "long.pid").exists())
        first.send_signal(signal.SIGTERM)
        first.wait(20)
        self.start()
        self.until(lambda: "adopted long" in self.log())
        go.write_text("")
        self.until(lambda: self.exit_of("long"))
        self.assertEqual(self.exit_of("long"), "7")
        self.assertEqual(self.order.read_text().split(), ["long"])   # it ran once

    def test_a_job_that_ended_while_no_runner_was_alive_keeps_its_exit_code(self):
        self.job("short", "sleep 2; exit 5")
        first = self.start()
        self.until(lambda: (self.run_ / "short.pid").exists() and self.order.exists())
        first.kill()
        first.wait(10)
        self.until(lambda: (self.run_ / "short.rc").exists())
        self.start()
        self.until(lambda: self.exit_of("short"))
        self.assertEqual(self.exit_of("short"), "5")

    def test_a_job_a_reboot_killed_runs_again_once_and_a_shard_does_not(self):
        me = os.getpid()   # a live pid: after a reboot the old number may be anyone's
        for i, name in enumerate(("lost", "twice", SHARD, "posts"), 1):
            self.job(name, "# no-rerun: it posts a status" if name == "posts" else "")
            (self.q / "lanes" / (name + ".cmd")).rename(self.run_ / (name + ".cmd"))
            (self.run_ / (name + ".pid")).write_text("%d %d\n" % (i, me))
            os.utime(self.run_ / (name + ".pid"), (1000, 1000))   # before this boot
        (self.run_ / "twice.requeued").write_text("")
        self.start()
        self.until(lambda: self.exit_of("lost") and self.exit_of("twice") and self.exit_of(SHARD) and self.exit_of("posts"))
        self.until(lambda: not list(self.run_.iterdir()))   # the runner writes the EXIT line first, then moves the files
        self.assertEqual([self.exit_of(n) for n in ("lost", "twice", SHARD, "posts")], ["0", "unknown", "unknown", "unknown"])
        self.assertEqual(self.order.read_text().split(), ["lost"])

    def reboot(self, runner, cut=(), inner=()):
        """An ordinary restart: the runner and every process get a SIGTERM; then the files are older than the boot."""
        runner.send_signal(signal.SIGTERM)
        runner.wait(20)
        for pidfile in inner:   # a program inside the job goes first, its lane_job.sh a moment later
            os.kill(int(pidfile.read_text()), signal.SIGTERM)
        time.sleep(0.4)
        for name in cut:
            os.kill(int((self.run_ / (name + ".pid")).read_text().split()[1]), signal.SIGTERM)
        self.until(lambda: all((self.run_ / (n + ".rc")).exists() for n in cut))
        for f in self.run_.glob("*.pid"):
            os.utime(f, (1000, 1000))

    def test_a_job_the_shutdown_ended_runs_again_once_and_one_that_failed_by_itself_does_not(self):
        self.env["AFTERMATH_LANES"] = "4"
        go, prog = self.tmp / "go", self.tmp / "prog"
        self.job("cut", "for i in $(seq 200); do sleep 0.2; done")
        self.job("inner", 'sleep 60 & echo $! > "%s.tmp"; mv "%s.tmp" "%s"; wait $! || exit 1' % (prog, prog, prog))
        self.job("failed", 'until [ -e "%s" ]; do sleep 0.1; done; exit 3' % go)
        self.job("posts", "# no-rerun: it posts a status\nfor i in $(seq 200); do sleep 0.2; done")
        first = self.start()
        self.until(lambda: self.order.exists() and len(self.order.read_text().split()) == 4 and prog.exists() and len(list(self.run_.glob("*.pid"))) == 4)
        first.send_signal(signal.SIGTERM)
        first.wait(20)
        go.write_text("")   # it fails by itself, with no runner there to see it
        self.until(lambda: (self.run_ / "failed.rc").exists())
        self.reboot(first, cut=("cut", "inner", "posts"), inner=(prog,))
        prog.unlink()
        second = self.start()
        self.until(lambda: self.order.read_text().split().count("cut") == 2 and self.order.read_text().split().count("inner") == 2 and prog.exists())
        self.until(lambda: self.exit_of("failed") and self.exit_of("posts") and len(list(self.run_.glob("*.pid"))) == 2)
        self.assertEqual((self.exit_of("failed"), self.exit_of("posts")), ("3", "143"))
        self.reboot(second, cut=("cut", "inner"), inner=(prog,))
        self.start()
        self.until(lambda: self.exit_of("cut") and self.exit_of("inner"))
        self.until(lambda: not list(self.run_.iterdir()))
        self.assertEqual((self.exit_of("cut"), self.exit_of("inner")), ("143", "1"))
        self.assertEqual(sorted(self.order.read_text().split()), ["cut", "cut", "failed", "inner", "inner", "posts"])

    def test_a_job_told_to_stop_just_before_its_runner_is_still_there_after_the_restart(self):
        self.job("cut", "for i in $(seq 200); do sleep 0.2; done")
        first = self.start()
        self.until(lambda: (self.run_ / "cut.pid").exists() and self.order.exists())
        os.kill(int((self.run_ / "cut.pid").read_text().split()[1]), signal.SIGTERM)
        self.until(lambda: (self.run_ / "cut.rc").exists())
        time.sleep(7)   # more than one look of the runner
        self.assertIsNone(self.exit_of("cut"))
        self.reboot(first)
        self.start()
        self.until(lambda: self.order.read_text().split() == ["cut", "cut"])

    def test_a_job_stopped_by_hand_ends_with_its_code(self):
        self.env["AFTERMATH_LANES_CUT_WAIT_S"] = "3"
        self.job("stop", "for i in $(seq 200); do sleep 0.2; done")
        self.start()
        self.until(lambda: (self.run_ / "stop.pid").exists() and self.order.exists())
        os.kill(int((self.run_ / "stop.pid").read_text().split()[1]), signal.SIGTERM)
        self.until(lambda: self.exit_of("stop"))
        self.assertEqual((self.exit_of("stop"), self.order.read_text().split()), ("143", ["stop"]))

    def test_a_job_alive_as_itself_is_adopted_even_when_the_clock_says_it_is_older_than_the_boot(self):
        go = self.tmp / "go"
        self.job("alive", 'until [ -e "%s" ]; do sleep 0.2; done; exit 4' % go)
        first = self.start()
        self.until(lambda: (self.run_ / "alive.pid").exists() and self.order.exists())
        first.kill()
        first.wait(10)
        os.utime(self.run_ / "alive.pid", (1000, 1000))
        self.start()
        self.until(lambda: "adopted alive" in self.log())
        go.write_text("")
        self.until(lambda: self.exit_of("alive"))
        self.assertEqual((self.exit_of("alive"), self.order.read_text().split()), ("4", ["alive"]))

    def test_an_adopted_job_ends_with_its_exit_code_though_its_pid_is_someone_elses(self):
        self.job("done-long-ago")
        (self.q / "lanes/done-long-ago.cmd").rename(self.run_ / "done-long-ago.cmd")
        (self.run_ / "done-long-ago.pid").write_text("1 %d\n" % os.getpid())
        self.start()
        self.until(lambda: "adopted done-long-ago" in self.log())
        (self.run_ / "done-long-ago.rc").write_text("6\n")
        self.until(lambda: self.exit_of("done-long-ago"))
        self.assertEqual(self.exit_of("done-long-ago"), "6")

    def test_a_sigterm_to_a_lane_job_reaches_the_job(self):
        self.job("stop", 'trap "echo got-term; exit 9" TERM; for i in $(seq 100); do sleep 0.2; done')
        self.start()
        self.until(lambda: (self.run_ / "stop.pid").exists() and self.order.exists())
        time.sleep(0.5)
        os.kill(int((self.run_ / "stop.pid").read_text().split()[1]), signal.SIGTERM)   # smoke.py stop_shards
        self.until(lambda: self.exit_of("stop"))
        self.assertEqual(self.exit_of("stop"), "9")
        self.assertIn("got-term", (self.done / "stop.log").read_text())


class Install(Bed):
    def test_the_entry_starts_at_login_again_after_an_end_and_leaves_jobs_alone(self):
        r = subprocess.run(["bash", str(GATE / "install_lanes.sh"), "--lanes", "12", "--load", "30"], env={**self.env, "INSTALL_LANES_NO_LOAD": "1"},
                           capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        p = plistlib.loads((self.tmp / "Library/LaunchAgents/com.hiwave.lanes.plist").read_bytes())
        self.assertEqual([p[k] for k in ("KeepAlive", "RunAtLoad", "AbandonProcessGroup", "LimitLoadToSessionType")], [True, True, True, "Aqua"])
        self.assertEqual(p["EnvironmentVariables"]["AFTERMATH_LANES"], "12")
        self.assertEqual(subprocess.run(["bash", str(GATE / "install_lanes.sh"), "--lanes", "x"], env=self.env, capture_output=True, timeout=30).returncode, 2)

    def install_again(self, **env):
        """install_lanes.sh over a loaded entry. This launchctl keeps an entry for three looks after bootout and, as the
        real one, refuses to load over it."""
        entry, calls = self.tmp / "entry", self.tmp / "calls"
        entry.write_text("loaded")
        fake = self.tmp / "bin/launchctl"
        fake.parent.mkdir(exist_ok=True)
        fake.write_text("""#!/bin/bash
echo "$1" >> '%(c)s'
case $1 in
  bootout) echo 3 > '%(e)s' ;;
  print) [ -e '%(e)s' ] || exit 113
         n=$(cat '%(e)s'); case $n in 1) rm '%(e)s' ;; [0-9]*) echo $((n - 1)) > '%(e)s' ;; esac ;;
  bootstrap) [ -e '%(e)s' ] && { echo "Bootstrap failed: 5: Input/output error" >&2; exit 5; }; echo loaded > '%(e)s' ;;
esac
""" % {"c": calls, "e": entry})
        fake.chmod(0o755)
        r = subprocess.run(["bash", str(GATE / "install_lanes.sh"), "--lanes", "12", "--load", "30"], capture_output=True, text=True, timeout=60,
                           env={**self.env, "PATH": "%s:%s" % (fake.parent, os.environ["PATH"]), **env})
        return r, entry, calls.read_text().split()

    def test_a_second_install_waits_for_the_old_entry_to_go(self):
        r, entry, calls = self.install_again()
        self.assertEqual((r.returncode, entry.read_text().strip()), (0, "loaded"), r.stderr)
        self.assertEqual((calls[0], calls[-1], calls.count("bootstrap")), ("bootout", "bootstrap", 1))

    def test_an_old_entry_that_stays_is_said_and_not_loaded_over(self):
        r, _, calls = self.install_again(INSTALL_LANES_WAIT_S="1")
        self.assertEqual(r.returncode, 1)
        self.assertIn("run this again", r.stderr)
        self.assertNotIn("bootstrap", calls)


if __name__ == "__main__":
    unittest.main()
