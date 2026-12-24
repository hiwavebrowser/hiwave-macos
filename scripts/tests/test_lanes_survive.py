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
        self.limits(DISK_BUILD_MIN_GB=0, DISK_SHARD_MIN_GB=0)
        self.ps = []

    def tearDown(self):
        for p in self.ps:
            if p.poll() is None:
                p.kill()
                p.wait(10)
        for f in self.run_.glob("*.pid"):   # jobs of ours that a killed runner left
            try:
                os.kill(int(f.read_text().split()[1]), signal.SIGTERM)
            except (OSError, ValueError, IndexError):
                pass
        shutil.rmtree(self.tmp, ignore_errors=True)

    def limits(self, **kv):
        (self.state / "limits.env").write_text("".join("%s=%d\n" % i for i in kv.items()))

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
        self.until(lambda: sum(p.poll() == 75 for p in ps) == 5)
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
