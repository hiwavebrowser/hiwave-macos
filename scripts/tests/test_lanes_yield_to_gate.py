#!/usr/bin/env python3
"""LANE-YIELDS-TO-GATE (2026-12-18): the Aftermath lanes runner (scripts/gate/aftermath_lanes.sh) starts no lane job
while the serial runner (scripts/gate/aftermath_runner.sh) is running a batch gate (a job named a-gate*). A lane job
(cargo checks and three crate suites, 11:22-11:45) overlapped gate 256's headless step, the load went to 8, and a
byte-cap test in that step failed: the gate went RED. gate.busy does not cover it: a gate holds gate.busy only for its
timed stages, not for its crate suites.

The signal is the serial runner's own log ($GATE_QUEUE_DIR/runner.log): its last "run <name>" with no "done", no
runner stop or start after it, and no EXIT line in done/<name>.log yet; and the runner that logged it still alive
(R2 FAIL 6414741510 on #2056: a runner killed, hung up or lost to a reboot writes no "runner stop", so the pid of
the last "runner start pid N" must still be a live aftermath_runner.sh, not a dead pid or one reused since).
Jobs already running finish; new ones wait, and the hold is logged once ("holding: gate job <name> is running").

Each case starts the lanes runner with a throwaway queue, writes the serial runner's log as a gate would, drops one
lane job, and watches whether it starts. macOS only (the runner reads vm.loadavg), as test_gate_state_dirs.py.

Pure Python standard library only (script-guards CI lane).
Run: python3 scripts/tests/test_lanes_yield_to_gate.py
"""
import os
import shutil
import signal
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

LANES = Path(__file__).resolve().parents[1] / "gate" / "aftermath_lanes.sh"


def has_loadavg():
    try:
        return subprocess.run(["sysctl", "-n", "vm.loadavg"], capture_output=True).returncode == 0
    except FileNotFoundError:
        return False


@unittest.skipUnless(has_loadavg(), "aftermath_lanes.sh reads vm.loadavg (macOS)")
class LanesYieldToGate(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="lanes_gate_"))
        self.queue = self.tmp / "state" / "queue"
        (self.queue / "lanes").mkdir(parents=True)
        (self.queue / "done").mkdir()
        (self.tmp / "state/limits.env").write_text("LANES_START_GAP_S=0\nLANES_BUILDS_MAX=9\nLANES_FULL_SOON_MIN=0\n")   # test_lanes_survive.py has the gap's tests
        env = {k: v for k, v in os.environ.items() if not k.startswith("GATE_")}
        env.update(HOME=str(self.tmp), GATE_STATE_DIR=str(self.tmp / "state"), GATE_LEGACY_QUEUE_LINK="",
                   GATE_LEGACY_LINK_UNTIL="2000-01-01", AFTERMATH_LANES_LOAD="100000",
                   GATE_BUSY_DIR=str(self.tmp / "share"))
        self.env = env
        self.p = None

    def tearDown(self):
        if getattr(self, "fake", None) is not None:
            os.killpg(self.fake.pid, signal.SIGKILL)  # the fake runner's own group: bash and its sleep
            self.fake.wait()
        if self.p is not None:
            self.p.send_signal(signal.SIGTERM)
            self.p.wait(timeout=10)
        shutil.rmtree(self.tmp, ignore_errors=True)

    def live_runner(self):
        """A live process whose command is `bash .../aftermath_runner.sh`, as the serial runner's is; its pid."""
        script = self.tmp / "aftermath_runner.sh"
        script.write_text("sleep 120\nexit 0\n")  # not a lone last command: bash must not exec it away
        # Its own session and no shared output, so tearDown ends its sleep too and no pipe stays open.
        self.fake = subprocess.Popen(["bash", str(script)], start_new_session=True,
                                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        return self.fake.pid

    def serial(self, *lines):
        with open(self.queue / "runner.log", "a") as f:
            for line in lines:
                f.write("[2026-12-18 11:19:47] %s\n" % line)

    def start(self):
        self.p = subprocess.Popen(["bash", str(LANES)], env=self.env, cwd=str(self.tmp),
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        (self.queue / "lanes" / "j1.cmd.tmp").write_text('echo "lane job ran"\n')
        os.rename(self.queue / "lanes" / "j1.cmd.tmp", self.queue / "lanes" / "j1.cmd")

    def started(self, within):
        deadline = time.time() + within
        while time.time() < deadline:
            if (self.queue / "done" / "j1.log").exists():
                return True
            time.sleep(0.2)
        return False

    def lanes_log(self):
        p = self.queue / "lanes" / "lanes.log"
        return p.read_text() if p.exists() else ""

    def test_a_running_full_check_is_named_for_the_ci_runners_and_a_worker_job_is_not(self):
        share = self.tmp / "share"
        share.mkdir()
        self.start()
        self.assertTrue(self.started(15))
        self.assertFalse((share / "gate.full").exists())
        (self.queue / "lanes" / "smk-pr1-0123abcd.cmd").write_text("sleep 8\n")
        end = time.time() + 30
        while time.time() < end and not (share / "gate.full").exists():
            time.sleep(0.2)
        name, _, pid = (share / "gate.full").read_text().split()
        self.assertEqual(name, "smk-pr1-0123abcd")
        os.kill(int(pid), 0)   # what the hook looks for
        end = time.time() + 30
        while time.time() < end and (share / "gate.full").exists():
            time.sleep(0.2)
        self.assertFalse((share / "gate.full").exists())

    def test_no_lane_job_starts_while_the_smokes_window_holds_gate_smoke(self):
        share = self.tmp / "share"
        share.mkdir()
        (share / "gate.smoke").write_text("smoke-rw #2085 since 2026-12-21 07:46:39 pid %d\n" % self.live_runner())
        self.start()
        self.assertFalse(self.started(8), "a lane job started while the smoke's real window held gate.smoke")
        (share / "gate.smoke").unlink()
        self.assertTrue(self.started(15), "the lane job did not start after gate.smoke came down")

    def test_no_lane_job_starts_while_a_gate_runs_and_one_starts_when_it_ends(self):
        self.serial("runner start pid %d (tty none)" % self.live_runner(), "run a-gate256")
        (self.queue / "done" / "a-gate256.log").write_text("[2026-12-18 11:19:47] START a-gate256\n")
        self.start()
        self.assertFalse(self.started(12), "a lane job started while gate a-gate256 was running")
        self.assertEqual(self.lanes_log().count("holding: gate job a-gate256 is running"), 1, self.lanes_log())
        with open(self.queue / "done" / "a-gate256.log", "a") as f:
            f.write("EXIT 0 2026-12-18 11:53:35\n")
        self.serial("done a-gate256 rc=0")
        self.assertTrue(self.started(15), "the lane job did not start after the gate ended")

    def test_no_lane_job_starts_while_a_fixed_tip_run_is_due_and_an_idle_one_holds_nothing(self):
        """The due run waits behind another serial job; the lanes start nothing until it has run (owner 2026-12-24)."""
        self.serial("runner start pid %d (tty none)" % self.live_runner(), "run viz-1")
        due = self.queue / "a-gate-tip-20261224-1700-day.cmd"
        due.write_text("true\n")
        self.start()
        self.assertFalse(self.started(8), "a lane job started while a tip run was due")
        self.assertIn("holding: a-gate-tip-20261224-1700-day is due", self.lanes_log())
        due.rename(self.queue / "a-gate-tip-20261224-1750-idle.cmd")
        self.assertTrue(self.started(15), "the lane job did not start beside a waiting idle run")

    def test_the_running_checks_shards_start_while_a_tip_run_waits_for_it(self):
        self.serial("runner start pid %d (tty none)" % self.live_runner(), "run a-gate-tip-20261224-1700-day")
        (self.queue / "done" / "a-gate-tip-20261224-1700-day.log").write_text("[2026-12-24 17:00:00] waits for smk-pr1-0123abcd\n")
        shard = "smoke1-0123abcd-01234567-rustkit-engine-s0"
        (self.queue / "lanes" / (shard + ".cmd")).write_text("true\n")
        self.start()
        deadline = time.time() + 15
        while time.time() < deadline and not (self.queue / "done" / (shard + ".log")).exists():
            time.sleep(0.2)
        self.assertTrue((self.queue / "done" / (shard + ".log")).exists(), self.lanes_log())
        self.assertFalse(self.started(4), "a worker job started beside a tip run")

    TIP = "a-gate-tip-20261225-1300-day"

    def waiting_tip_run(self, minutes, last="waits for w-1", limits="LANES_BUILDS_MAX=2\n"):
        """A tip run that began so long ago and still waits for w-1, a build that runs in the lanes; two more builds are queued."""
        (self.tmp / "state/limits.env").write_text("LANES_START_GAP_S=0\nLANES_FULL_SOON_MIN=0\nDISK_BUILD_MIN_GB=0\n" + limits)
        lanes = self.queue / "lanes"
        (lanes / "w-1.cmd").write_text("sleep 60  # cargo\n")
        self.p = subprocess.Popen(["bash", str(LANES)], env=self.env, cwd=str(self.tmp), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.until(lanes / "running/w-1.pid")
        since = time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(time.time() - minutes * 60))
        (self.queue / "done" / (self.TIP + ".log")).write_text("[%s] START %s\n[%s] %s\n" % (since, self.TIP, since, last))
        self.serial("runner start pid %d (tty none)" % self.live_runner(), "run " + self.TIP)
        for i, n in enumerate(("w-2", "w-3")):
            f = lanes / (n + ".tmp")
            f.write_text("sleep 3  # cargo\n")
            os.utime(f, (1000 + i, 1000 + i))
            os.rename(f, lanes / (n + ".cmd"))

    def until(self, path, within=20):
        end = time.time() + within
        while time.time() < end and not path.exists():
            time.sleep(0.2)
        return path.exists()

    def test_a_tip_run_that_waited_half_an_hour_lets_one_more_build_in_and_no_second(self):
        self.waiting_tip_run(31)
        lanes, done = self.queue / "lanes", self.queue / "done"
        self.assertTrue(self.until(lanes / "running/w-2.beside"), self.lanes_log())   # tip.py does not wait for it
        self.assertEqual((lanes / "running/w-2.beside").read_text().strip(), self.TIP)
        self.assertIn("w-2 starts beside %s, which has waited 30 min" % self.TIP, self.lanes_log())
        self.assertTrue(self.until(done / "w-2.cmd"), self.lanes_log())
        self.assertFalse((lanes / "running/w-2.beside").exists())
        self.assertFalse(self.until(done / "w-3.log", 8), "a second one started: " + self.lanes_log())

    def test_no_build_goes_in_beside_a_tip_run_too_early_or_when_it_no_longer_waits_or_only_one_may_run(self):
        for case in ({"minutes": 28}, {"minutes": 31, "last": "tip 0123abcde against fedcba987"}, {"minutes": 31, "limits": "LANES_BUILDS_MAX=1\n"}):
            with self.subTest(case):
                self.waiting_tip_run(**case)
                self.assertFalse(self.until(self.queue / "done/w-2.log", 7), self.lanes_log())
            self.doCleanups()
            self.tearDown()
            self.setUp()
            self.fake = None

    def test_a_named_job_starts_although_as_many_builds_run_as_may(self):
        self.waiting_tip_run(1)
        waits = self.queue / "lanes/gate-waits"
        waits.mkdir()
        (waits / self.TIP).write_text("w-3\n")
        self.assertTrue(self.until(self.queue / "done/w-3.log"), self.lanes_log())
        self.assertFalse((self.queue / "done/w-2.log").exists(), self.lanes_log())

    def test_a_due_tip_run_nobody_can_start_does_not_hold_the_lanes(self):
        self.serial("runner start pid 999999 (tty none)")
        (self.queue / "a-gate-tip-20261224-1700-day.cmd").write_text("true\n")
        self.start()
        self.assertTrue(self.started(15), "a dead serial runner's queue held the lanes")

    def test_the_whole_log_is_read_once_however_many_polls_a_hold_lasts(self):
        # Delta R2 6414930895 on #2056: each poll reads the last 200 lines; the runner's start line, when older,
        # is read from the whole log once and kept. A `sed` on PATH counts the reads that name runner.log.
        log = self.queue / "runner.log"
        count = self.tmp / "whole-reads"
        bindir = self.tmp / "bin"
        bindir.mkdir()
        (bindir / "sed").write_text('#!/bin/bash\nfor a in "$@"; do [ "$a" = "%s" ] && echo x >> "%s"; done\n'
                                    'exec /usr/bin/sed "$@"\n' % (log, count))
        os.chmod(bindir / "sed", 0o755)
        self.env["PATH"] = "%s:%s" % (bindir, self.env.get("PATH", "/usr/bin:/bin"))
        self.serial("runner start pid %d (tty none)" % self.live_runner())
        self.serial(*["run probe-%d" % i for i in range(250)])  # the start line is older than the tail
        self.serial("run a-gate256")
        (self.queue / "done" / "a-gate256.log").write_text("START a-gate256\n")
        self.start()
        self.assertFalse(self.started(17), "a lane job started while gate a-gate256 was running")
        self.assertIn("holding: gate job a-gate256 is running", self.lanes_log())
        reads = len(count.read_text().splitlines()) if count.exists() else 0
        self.assertEqual(reads, 1, "the whole runner.log was read %d times over 3+ polls" % reads)

    def test_a_dead_runner_costs_one_whole_log_read(self):
        # R2 6419897941 on #2061 (should-fix): the first poll read the whole log for the start line, then again
        # because that pid was dead. A dead runner, with the log not growing, costs one read in all.
        log = self.queue / "runner.log"
        count = self.tmp / "whole-reads"
        bindir = self.tmp / "bin"
        bindir.mkdir()
        (bindir / "sed").write_text('#!/bin/bash\nfor a in "$@"; do [ "$a" = "%s" ] && echo x >> "%s"; done\n'
                                    'exec /usr/bin/sed "$@"\n' % (log, count))
        os.chmod(bindir / "sed", 0o755)
        self.env["PATH"] = "%s:%s" % (bindir, self.env.get("PATH", "/usr/bin:/bin"))
        gone = subprocess.Popen(["true"])
        gone.wait()
        self.serial("runner start pid %d (tty none)" % gone.pid)
        self.serial(*["run probe-%d" % i for i in range(250)])
        self.serial("run a-gate256")
        (self.queue / "done" / "a-gate256.log").write_text("START a-gate256\n")
        self.start()
        self.assertTrue(self.started(15), "a dead runner's gate held the lanes: %s" % self.lanes_log())
        (self.queue / "lanes" / "j2.cmd.tmp").write_text('sleep 1\n')
        os.rename(self.queue / "lanes" / "j2.cmd.tmp", self.queue / "lanes" / "j2.cmd")
        time.sleep(8)
        reads = len(count.read_text().splitlines()) if count.exists() else 0
        self.assertEqual(reads, 1, "a dead runner cost %d whole-log reads" % reads)

    def test_a_runner_restarted_more_than_a_tail_ago_still_holds_for_its_gate(self):
        # R2 6415070282 on #2056: runner A's pid is cached; A dies, runner B starts and 250 lines pass before the next
        # poll, so B's start is not in the tail. The dead cached pid must send the poll back to the whole log once.
        self.serial("runner start pid %d (tty none)" % self.live_runner())
        self.start()  # j1 runs (no gate), and the poll caches runner A's pid
        self.assertTrue(self.started(15), "the first lane job did not start: %s" % self.lanes_log())
        os.killpg(self.fake.pid, signal.SIGKILL)
        self.fake.wait()
        self.serial("runner start pid %d (tty none)" % self.live_runner())  # runner B
        self.serial(*["run probe-%d" % i for i in range(250)])
        self.serial("run a-gate257")
        (self.queue / "done" / "a-gate257.log").write_text("START a-gate257\n")
        (self.queue / "lanes" / "j2.cmd.tmp").write_text('echo "second lane job ran"\n')
        os.rename(self.queue / "lanes" / "j2.cmd.tmp", self.queue / "lanes" / "j2.cmd")
        time.sleep(12)
        self.assertFalse((self.queue / "done" / "j2.log").exists(), "a lane job started during gate a-gate257 "
                         "under a restarted runner: %s" % self.lanes_log())
        self.assertIn("holding: gate job a-gate257 is running", self.lanes_log())

    def test_a_dead_runner_marked_stale_does_not_hide_a_later_runner_s_gate(self):
        # R2 6419897941 on #2061: A holds for its gate and dies; a poll marks A's pid stale (the lane job then runs).
        # B starts and 250 lines pass while no lane job waits, so no poll sees B's start in the tail. A job queued
        # during B's gate must hold: the log grew since the stale mark, so it is read again.
        self.serial("runner start pid %d (tty none)" % self.live_runner(), "run a-gate256")
        (self.queue / "done" / "a-gate256.log").write_text("START a-gate256\n")
        self.start()
        self.assertFalse(self.started(8), "j1 started while runner A ran gate a-gate256")
        os.killpg(self.fake.pid, signal.SIGKILL)
        self.fake.wait()
        self.assertTrue(self.started(15), "j1 did not start after runner A died: %s" % self.lanes_log())
        time.sleep(6)  # no lane job waits: no poll
        self.serial("runner start pid %d (tty none)" % self.live_runner())  # runner B
        self.serial(*["run probe-%d" % i for i in range(250)])
        self.serial("run a-gate257")
        (self.queue / "done" / "a-gate257.log").write_text("START a-gate257\n")
        (self.queue / "lanes" / "j2.cmd.tmp").write_text('echo "second lane job ran"\n')
        os.rename(self.queue / "lanes" / "j2.cmd.tmp", self.queue / "lanes" / "j2.cmd")
        time.sleep(12)
        self.assertFalse((self.queue / "done" / "j2.log").exists(), "a lane job started during runner B's gate "
                         "a-gate257 after runner A was marked stale: %s" % self.lanes_log())

    def test_a_serial_job_that_is_not_a_gate_does_not_hold_the_lanes(self):
        self.serial("run mrf-probe")
        (self.queue / "done" / "mrf-probe.log").write_text("START mrf-probe\n")
        self.start()
        self.assertTrue(self.started(15), "a non-gate serial job held the lanes: %s" % self.lanes_log())

    def test_a_gate_whose_runner_died_without_a_stop_line_does_not_hold_the_lanes(self):
        # R2 FAIL 6414741510 on #2056: SIGKILL, a hangup or a reboot leaves no "runner stop"; the pid is gone.
        gone = subprocess.Popen(["true"])
        gone.wait()
        self.serial("runner start pid %d (tty none)" % gone.pid, "run a-gate256")
        (self.queue / "done" / "a-gate256.log").write_text("START a-gate256\n")
        self.start()
        self.assertTrue(self.started(15), "a dead runner's gate held the lanes: %s" % self.lanes_log())

    def test_a_runner_pid_reused_by_another_process_does_not_hold_the_lanes(self):
        # After a reboot the logged pid may belong to anything: only a live aftermath_runner.sh holds.
        self.serial("runner start pid %d (tty none)" % os.getpid(), "run a-gate256")
        (self.queue / "done" / "a-gate256.log").write_text("START a-gate256\n")
        self.start()
        self.assertTrue(self.started(15), "a reused runner pid held the lanes: %s" % self.lanes_log())

    def test_a_gate_whose_runner_stopped_mid_job_does_not_hold_the_lanes(self):
        # The runner's TERM trap logs its stop; the job got the signal and will write no EXIT line.
        self.serial("run a-gate256", "runner stop pid 1")
        (self.queue / "done" / "a-gate256.log").write_text("START a-gate256\n")
        self.start()
        self.assertTrue(self.started(15), "a gate left behind by a stopped runner held the lanes: %s" % self.lanes_log())

    def queue_job(self, name):
        (self.queue / "lanes" / ("%s.cmd.tmp" % name)).write_text('echo "%s ran"\n' % name)
        os.rename(self.queue / "lanes" / ("%s.cmd.tmp" % name), self.queue / "lanes" / ("%s.cmd" % name))

    def test_the_lane_job_a_running_gate_waits_on_starts_and_no_other(self):
        # GATE-PREREQ-LANE (2026-12-18): a batch gate waits on its own lane check (sgNNN); with every lane job held
        # while the gate runs, both stalled. The gate names what it waits on in lanes/gate-waits/<gate job>: that job
        # starts, only while that gate runs; any other lane job still holds.
        self.serial("runner start pid %d (tty none)" % self.live_runner(), "run a-gate999")
        (self.queue / "done" / "a-gate999.log").write_text("START a-gate999\n")
        waits = self.queue / "lanes" / "gate-waits"
        waits.mkdir()
        (waits / "a-gate999").write_text("sg999\n")
        (waits / "a-gate998").write_text("j3\n")  # another gate's wait names j3: not this gate's, so it holds
        self.start()  # j1, queued first
        time.sleep(1)
        self.queue_job("sg999")
        self.queue_job("j3")
        deadline = time.time() + 15
        while time.time() < deadline and not (self.queue / "done" / "sg999.log").exists():
            time.sleep(0.2)
        self.assertTrue((self.queue / "done" / "sg999.log").exists(),
                        "sg999, which gate a-gate999 waits on, did not start: %s" % self.lanes_log())
        time.sleep(6)
        for other in ("j1", "j3"):
            self.assertFalse((self.queue / "done" / ("%s.log" % other)).exists(),
                             "%s started while gate a-gate999 ran: %s" % (other, self.lanes_log()))
        self.assertIn("gate job a-gate999 waits on lane job sg999", self.lanes_log())


    def test_a_waits_file_with_no_last_newline_or_crlf_endings_still_exempts_the_job(self):
        # R2 6420617411 on #2065: `read` drops a last line with no newline, and a CRLF line ends in "\r".
        self.serial("runner start pid %d (tty none)" % self.live_runner(), "run a-gate999")
        (self.queue / "done" / "a-gate999.log").write_text("START a-gate999\n")
        waits = self.queue / "lanes" / "gate-waits"
        waits.mkdir()
        (waits / "a-gate999").write_bytes(b"sg997\r\nsg998")  # CRLF, then a last line with no newline
        self.start()
        self.queue_job("sg998")
        deadline = time.time() + 15
        while time.time() < deadline and not (self.queue / "done" / "sg998.log").exists():
            time.sleep(0.2)
        self.assertTrue((self.queue / "done" / "sg998.log").exists(),
                        "sg998, the waits file's last line (no newline), did not start: %s" % self.lanes_log())
        self.queue_job("sg997")
        deadline = time.time() + 15
        while time.time() < deadline and not (self.queue / "done" / "sg997.log").exists():
            time.sleep(0.2)
        self.assertTrue((self.queue / "done" / "sg997.log").exists(),
                        "sg997, a CRLF line of the waits file, did not start: %s" % self.lanes_log())
        self.assertFalse((self.queue / "done" / "j1.log").exists(), "j1 started while gate a-gate999 ran")

    def test_a_waits_line_with_spaces_around_the_name_still_exempts_the_job(self):
        # R2 6421268322 on #2072: IFS= keeps the spaces, so "  sg996  " no longer matched sg996 and it stayed held.
        self.serial("runner start pid %d (tty none)" % self.live_runner(), "run a-gate999")
        (self.queue / "done" / "a-gate999.log").write_text("START a-gate999\n")
        waits = self.queue / "lanes" / "gate-waits"
        waits.mkdir()
        (waits / "a-gate999").write_bytes(b"  sg996 \t\n")
        self.start()
        self.queue_job("sg996")
        deadline = time.time() + 15
        while time.time() < deadline and not (self.queue / "done" / "sg996.log").exists():
            time.sleep(0.2)
        self.assertTrue((self.queue / "done" / "sg996.log").exists(),
                        "sg996, named with spaces around it, did not start: %s" % self.lanes_log())

if __name__ == "__main__":
    unittest.main()
