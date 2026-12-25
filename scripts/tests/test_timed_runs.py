#!/usr/bin/env python3
"""When a timed run may close the lanes, and what it does when it cannot measure: scripts/gate/gate_busy.sh (gate_timed_begin),
lane_time.py, timed_queue.sh. No cargo, no browser. Run: python3 scripts/tests/test_timed_runs.py"""
import os
import re
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

GATE = Path(__file__).resolve().parents[1] / "gate"
sys.path.insert(0, str(GATE))
import lane_time  # noqa: E402

T0 = time.mktime((2026, 12, 24, 4, 0, 0, 0, 0, -1))


def stamp(s):
    return time.strftime("[%Y-%m-%d %H:%M:%S]", time.localtime(T0 + s))


class LaneTime(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.d = Path(tmp.name)
        (self.d / "running").mkdir()
        rows, at = [], 0
        for name, took in (("cssv-1", 9000), ("cssv-2", 100), ("cssv-3", 700), ("cssv-4", 200), ("cssv-5", 300), ("cssv-6", 400),
                           ("smk-pr2172-9f0bf3b9", 1800)):   # cssv-1 is older than the last five of its kind
            rows += ["%s run %s slot 1 pid 7" % (stamp(at), name), "%s done %s slot 1 rc=0" % (stamp(at + took), name)]
            at += took
        (self.d / "lanes.log").write_text("\n".join(rows + ["%s holding: load 31 >= 30" % stamp(at), ""]))

    def job(self, name, began):
        p = self.d / "running" / (name + ".pid")
        p.write_text("1 7\n")
        os.utime(p, (T0 + began, T0 + began))

    def test_names_that_differ_in_numbers_and_commits_are_one_kind(self):
        self.assertEqual(lane_time.kind("smk-pr2283-92abdf27"), lane_time.kind("smk-pr2172-9f0bf3b9"))
        self.assertEqual(lane_time.kind("cssv-8"), "cssv-#")
        self.assertNotEqual(lane_time.kind("smk-g8-837382c7"), lane_time.kind("smk-pr2172-9f0bf3b9"))

    def test_the_longest_of_the_last_five_runs_counts_and_the_last_job_to_end_decides(self):
        self.assertEqual(lane_time.left(self.d, T0), (0, ""))   # nothing runs
        self.job("cssv-8", 0)
        self.assertEqual(lane_time.left(self.d, T0 + 100), (600, ""))
        self.job("smk-pr2283-92abdf27", 0)
        self.assertEqual(lane_time.left(self.d, T0 + 100), (1700, ""))

    def test_a_new_kind_or_an_overrun_is_unknown(self):
        self.job("cssv-8", 0)
        self.assertIn("runs for 701 s", lane_time.left(self.d, T0 + 701)[1])
        self.job("idb-6", 700)
        (self.d / "running" / "cssv-8.pid").unlink()
        self.assertIn("no earlier run", lane_time.left(self.d, T0 + 701)[1])


class Begin(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.d = Path(tmp.name)
        self.share, self.q = self.d / "share", self.d / "queue"
        (self.share / "locks").mkdir(parents=True)
        self.q.mkdir()
        (self.q / "own.cmd").write_text("")   # the serial runner leaves the .cmd of the job it runs in place
        (self.q / "runner.log").write_text("[2026-12-24 01:00:00] run own\n")
        self.lanes("print(0)")

    def lanes(self, body):
        (self.d / "lane_time.py").write_text(body + "\n")

    def ci(self):
        (self.share / "locks" / "ci.busy.7.build").write_text("x\n")

    def sh(self, body, **kw):
        env = {k: v for k, v in os.environ.items() if not k.startswith(("GATE_", "_GT_"))}
        env.update(GATE_BUSY_ENV=os.devnull, GATE_BUSY_DIR=str(self.share), HOME=str(self.d), GATE_QUEUE_DIR=str(self.q),
                   GATE_LANE_TIME=str(self.d / "lane_time.py"), GATE_BUSY_QUIET="1", GATE_BUSY_SETTLE="0", GATE_BUSY_POLL="1",
                   GATE_TIMED_PATTERN="nothing-of-%d-runs" % os.getpid(), GATE_TIMED_GIVE_UP_S="3", GATE_TIMED_ASIDE_S="1",
                   GATE_TIMED_OPEN_MAX_S="3", GATE_TIMED_FIXED="")
        env.update({k: str(v) for k, v in kw.items()})
        script = '. "%s"; marks() { (cd "%s"; ls gate.* 2>/dev/null | tr "\\n" " "; echo "$1"); }; %s' % (GATE / "gate_busy.sh", self.share, body)
        p = subprocess.run(["bash", "-c", script], env=env, capture_output=True, text=True, timeout=40)
        self.assertEqual(sorted(x.name for x in self.share.glob("gate.*")), [], "a marker was left up")
        return p

    def test_a_quiet_machine_is_taken_and_given_back(self):
        p = self.sh('gate_timed_begin a; marks up; gate_timed_end; marks down')
        self.assertIn("gate.busy up", p.stdout, p.stderr)
        self.assertIn("\ndown", "\n" + p.stdout)
        self.assertEqual(p.returncode, 0)

    def test_no_marker_goes_up_while_a_lane_job_has_long_to_go(self):
        for body in ("print(301)", "print('unknown: idb-6: no earlier run of its kind')", "raise SystemExit(1)"):
            self.lanes(body)
            p = self.sh('_gb_mark() { echo MARKED; }; gate_timed_begin a; echo MEASURED')
            self.assertEqual(p.returncode, 75, p.stdout)
            self.assertNotIn("MARKED", p.stdout)
            self.assertNotIn("MEASURED", p.stdout)   # the job ends: a caller that checks nothing does not measure
            self.assertIn("lanes:", p.stdout)

    def test_it_makes_way_for_a_waiting_window_job(self):
        self.lanes("print(900)")
        (self.q / "autofocus-rw.cmd").write_text("")
        p = self.sh("gate_timed_begin a", GATE_TIMED_OPEN_MAX_S=30)
        self.assertEqual(p.returncode, 76, p.stdout)
        self.assertIn("makes way", p.stdout)

    def test_it_does_not_make_way_for_another_timed_job(self):
        """Two of them would send each other to the end for as long as the lanes are busy; its own .cmd does not count either."""
        self.lanes("print(900)")
        (self.q / "c2x-ab-7.cmd").write_text('bash c2x_job.sh ab\nbash timed_queue.sh again "$0" $?\n')
        p = self.sh("gate_timed_begin a")
        self.assertEqual(p.returncode, 75, p.stdout)
        self.assertNotIn("makes way", p.stdout)

    def test_none_begins_just_before_a_fixed_run_of_the_tip_gate(self):
        at = lambda minutes: time.strftime("%H:%M", time.localtime(time.time() + 60 * minutes))
        for minutes, runs in ((18, False), (2, False), (-5, False), (22, True), (-12, True), (300, True)):   # a minute may pass meanwhile
            with self.subTest(minutes):
                slot = at(minutes)
                p = self.sh("gate_timed_begin a; echo MEASURED", GATE_TIMED_FIXED="%s %s" % (at(600), slot))
                self.assertEqual("MEASURED" in p.stdout, runs, p.stdout + p.stderr)
                self.assertEqual("the tip gate's %s run comes first" % slot in p.stdout, not runs, p.stdout)
        near = {"GATE_TIMED_FIXED": at(10), "GATE_TIMED_OPEN_MAX_S": 30}
        p = self.sh("gate_timed_begin a", GATE_TIMED_AFTER_TIP=int(time.time()) + 60, **near)
        self.assertEqual(p.returncode, 75, p.stdout)
        p = self.sh("gate_timed_begin a; echo MEASURED", GATE_TIMED_AFTER_TIP=int(time.time()) + 60, GATE_TIMED_FIXED=at(-3))   # that run has just been
        self.assertIn("MEASURED", p.stdout)
        p = self.sh("_GT_FIRST=$(date +%s); gate_timed_begin a; echo MEASURED", **near)   # a job that measures already goes on
        self.assertIn("MEASURED", p.stdout)
        p = self.sh("gate_timed_begin a; echo MEASURED", GATE_TIMED_FIRST_BY=int(time.time()) + 20, **near)   # and so does the nightly
        self.assertIn("MEASURED", p.stdout)
        (self.q / "a-gate-tip-20261224-1700-day.cmd").write_text("tip.py run --day\nbash timed_queue.sh after-tip\n")
        p = self.sh("gate_timed_begin a", **near)
        self.assertEqual(p.returncode, 76, p.stdout)   # and gives it the queue

    def test_the_fixed_runs_are_the_timers(self):
        import tip
        text = (GATE / "gate_busy.sh").read_text()
        self.assertEqual(re.search(r"\$\{GATE_TIMED_FIXED-([^}]*)\}", text)[1].split(), sorted(hm for hm, kind in tip.SLOTS.items() if kind != "periodic"))

    def test_a_live_lane_job_is_not_quiet_whatever_it_runs(self):
        run = self.q / "lanes" / "running"
        run.mkdir(parents=True)
        (run / "idb-6.pid").write_text("1 %d\n" % os.getpid())   # alive, and no build by its process name
        for nightly in (False, True):
            p = self.sh("gate_timed_begin a; echo MEASURED", **({"GATE_TIMED_FIRST_BY": int(time.time()) + 3} if nightly else {}))
            self.assertEqual(p.returncode, 75, p.stdout)
            self.assertNotIn("MEASURED", p.stdout)
            self.assertIn("lane job idb-6", p.stdout)
        gone = subprocess.Popen(["true"])
        gone.wait()
        (run / "idb-6.pid").write_text("1 %d\n" % gone.pid)   # left over from a job that ended
        self.assertIn("MEASURED", self.sh("gate_timed_begin a; echo MEASURED").stdout)

    def test_the_quiet_time_is_not_part_of_the_time_to_get_quiet(self):
        """Quiet at the very end of the give-up time is still in time. On a clock of its own: it goes on only in `sleep`."""
        p = self.sh('NOW=1000; date() { [ "$1" = +%s ] && echo $NOW || command date "$@"; }; sleep() { NOW=$((NOW + $1)); }; '
                    'T=$(date +%s); _gt_why() { [ $(( $(date +%s) - T )) -ge 3 ] || echo "a build / app: x"; }; gate_timed_begin a; echo MEASURED',
                    GATE_BUSY_QUIET=3)
        self.assertIn("MEASURED", p.stdout)

    def test_a_ci_job_keeps_the_lanes_open(self):
        self.ci()
        p = self.sh('_gb_mark() { echo MARKED; }; gate_timed_begin a')
        self.assertEqual(p.returncode, 75)
        self.assertNotIn("MARKED", p.stdout)

    def test_closed_lanes_open_again_when_it_does_not_get_quiet(self):
        """The lanes looked nearly done, then the job in them went on."""
        p = self.sh('_gt_why() { ls "$GATE_BUSY_DIR"/gate.handed >/dev/null && echo "a build / app: x"; }; gate_timed_begin a')
        self.assertEqual(p.returncode, 75, p.stdout)
        self.assertRegex(p.stdout, r"not run: not quiet by \d\d:\d\d \(a build / app: x\)")

    def test_a_job_with_results_to_keep_goes_on_without_measuring(self):
        self.lanes("print(900)")
        p = self.sh('gate_timed_not_run() { echo "WHY $1"; }; gate_timed_begin a || echo "rc=$?"; echo scored')
        self.assertIn("WHY the lanes did not empty", p.stdout)
        self.assertIn("rc=75\nscored", p.stdout)

    def test_the_runs_of_one_job_share_twenty_minutes_and_keep_the_lanes_closed(self):
        p = self.sh('gate_timed_begin a; gate_timed_end; marks between; gate_timed_begin b; gate_timed_end; sleep 3; gate_timed_begin c; echo C',
                    GATE_TIMED_KEEP=1, GATE_TIMED_HOLD_MAX_S=4)
        self.assertIn("gate.handed between", p.stdout)
        self.assertEqual(p.returncode, 75, p.stdout)
        self.assertNotIn("C\n", p.stdout.replace("CI", ""))
        p = self.sh('gate_timed_begin a; gate_timed_end; gate_timed_over; marks over', GATE_TIMED_KEEP=1)
        self.assertIn("\nover", "\n" + p.stdout)

    def test_a_second_run_does_not_wait_with_the_lanes_open_again(self):
        self.lanes("import os,pathlib; p=pathlib.Path(%r); print(0 if not p.exists() else 900); p.write_text('x')" % str(self.d / "asked"))
        p = self.sh('gate_timed_begin a; gate_timed_end; gate_timed_begin b; echo B', GATE_TIMED_KEEP=1)
        self.assertIn("B\n", p.stdout)

    def test_the_nightly_closes_the_lanes_at_once_and_waits_until_its_time(self):
        self.lanes("print(9000)")
        self.ci()
        now = int(time.time())
        p = self.sh('gate_timed_claim night; marks building; gate_timed_begin a; echo A', GATE_TIMED_FIRST_BY=now + 4, GATE_TIMED_LAST_BY=now + 60)
        self.assertIn("gate.handed building", p.stdout)
        self.assertEqual(p.returncode, 75, p.stdout)
        self.assertGreaterEqual(time.time(), now + 4)
        self.assertNotIn("A\n", p.stdout)

    def test_a_nightly_that_began_in_time_goes_on_until_its_last_time(self):
        now = int(time.time())
        p = self.sh('gate_timed_begin a; gate_timed_end; sleep 4; gate_timed_begin b; echo B; gate_timed_end; GATE_TIMED_LAST_BY=1; gate_timed_begin c; echo C',
                    GATE_TIMED_FIRST_BY=now + 4, GATE_TIMED_LAST_BY=now + 60)
        self.assertIn("B\n", p.stdout, p.stderr)
        self.assertNotIn("C\n", p.stdout)
        self.assertEqual(p.returncode, 75)

    def test_after_a_tip_gate_it_measures_at_once_unless_the_gate_had_nothing_to_do_and_lane_jobs_go_on(self):
        p = self.sh('gate_timed_begin a; echo A', GATE_TIMED_AFTER_TIP=int(time.time()) + 30)
        self.assertIn("A\n", p.stdout)
        self.lanes("print(9000)")
        p = self.sh('gate_timed_begin a; echo A', GATE_TIMED_AFTER_TIP=int(time.time()) + 30)
        self.assertEqual((p.returncode, "A\n" in p.stdout), (75, False))
        self.assertIn("about 9000 s left", p.stdout)
        self.lanes("print(0)")
        p = self.sh('gate_timed_begin a; echo A', GATE_TIMED_AFTER_TIP=int(time.time()) - 1)
        self.assertEqual((p.returncode, "A\n" in p.stdout), (75, False))


class Queue(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.q = Path(tmp.name)
        (self.q / "done").mkdir()

    def run_(self, *args, **kw):
        env = {**os.environ, "GATE_QUEUE_DIR": str(self.q), **{k: str(v) for k, v in kw.items()}}
        env.pop("TIMED_NO_REQUEUE", None)
        return subprocess.run(["bash", str(GATE / "timed_queue.sh"), *map(str, args)], env=env, capture_output=True, text=True, timeout=30)

    def cmd(self, name, body, where="", age=1000):
        p = self.q / where / (name + ".cmd")
        p.parent.mkdir(exist_ok=True)
        p.write_text(body)
        os.utime(p, (time.time() - age,) * 2)
        return p

    def names(self, where=""):
        return sorted(p.name for p in (self.q / where).glob("*.cmd"))

    def test_not_run_goes_to_the_end_and_the_third_time_waits_for_the_tip_gate(self):
        job = self.cmd("c2x-dev-63ba9b656", "exit 75\n")
        window = self.cmd("autofocus-rw", "", age=10)
        for tried in (1, 2):
            p = self.run_("again", job, 75)
            self.assertEqual(p.returncode, 75)
            job.unlink()   # the serial runner moves the .cmd it ran to done/
            job = next(self.q.glob("c2x-*.cmd"))
            self.assertRegex(job.name, r"^c2x-dev-63ba9b656\.t%d-\d+\.cmd$" % tried)
            self.assertGreater(job.stat().st_mtime, window.stat().st_mtime)
        self.run_("again", job, 75)
        job.unlink()
        self.assertEqual(self.names(), ["autofocus-rw.cmd"])
        self.assertEqual(self.names("after-tip"), ["c2x-dev-63ba9b656.cmd"])

    def test_making_way_is_not_a_try_and_a_result_is_not_queued_again(self):
        job = self.cmd("c2x-dev-63ba9b656.t2-1", "")
        self.assertEqual(self.run_("again", job, 76).returncode, 76)
        self.assertEqual(len([n for n in self.names() if ".t2-" in n]), 2)
        for rc in (0, 1, 143):
            self.assertEqual(self.run_("again", job, rc).returncode, rc)
        self.assertEqual(len(self.names()), 2)

    def test_after_the_tip_gate_the_waiting_timed_jobs_run_and_nothing_else(self):
        log = self.q / "ran"
        self.cmd("c2x-dev-a", 'echo "a $GATE_TIMED_AFTER_TIP" >> %s\n' % log, "after-tip")
        was = self.cmd("c2x-ab-7.t1-5", "echo b >> %s; exit 75\n" % log).stat().st_mtime
        self.cmd("c2x-ab-8", "echo c >> %s\n" % log, age=900)
        self.cmd("autofocus-rw", "echo window >> %s\n" % log)
        p = self.run_("after-tip")
        self.assertRegex(log.read_text(), r"^a \d+\nb\nc\n$", p.stdout)
        self.assertEqual(self.names(), ["autofocus-rw.cmd", "c2x-ab-7.t1-5.cmd"])   # not run: back in the serial queue, at its place and with its tries
        self.assertAlmostEqual((self.q / "c2x-ab-7.t1-5.cmd").stat().st_mtime, was, places=2)
        self.assertEqual(self.names("after-tip"), [])

    def test_a_job_that_asks_again_itself_is_not_queued_twice_after_the_tip_gate(self):
        self.cmd("c2x-dev-a", 'bash "%s" again "$0" 75\n' % (GATE / "timed_queue.sh"), "after-tip")
        self.run_("after-tip")
        self.assertEqual((self.names(), self.names("after-tip")), ([], ["c2x-dev-a.cmd"]))

    def test_a_job_that_is_stopped_after_the_tip_gate_is_not_lost(self):
        """TERM to the step's whole group, as tip.py's job sends it: the job that runs ends, no other starts, both stay."""
        log = self.q / "ran"
        self.cmd("c2x-dev-a", "echo a >> %s; sleep 30\n" % log, "after-tip", age=2000)
        self.cmd("c2x-dev-b", "echo b >> %s\n" % log, "after-tip")
        env = {**os.environ, "GATE_QUEUE_DIR": str(self.q)}
        p = subprocess.Popen(["bash", str(GATE / "timed_queue.sh"), "after-tip"], env=env, start_new_session=True, stdout=subprocess.DEVNULL)
        end = time.time() + 10
        while not log.exists() and time.time() < end:
            time.sleep(0.05)
        os.killpg(p.pid, signal.SIGTERM)
        p.wait(10)
        self.assertEqual(log.read_text(), "a\n")
        self.assertEqual(self.names("after-tip"), ["c2x-dev-a.cmd", "c2x-dev-b.cmd"])

    def test_no_job_starts_once_the_time_after_the_tip_gate_is_up(self):
        self.cmd("c2x-dev-a", "echo ran\n", "after-tip")
        self.cmd("c2x-dev-b", "echo ran\n")
        p = self.run_("after-tip", TIMED_AFTER_TIP_S=0)
        self.assertIn("keeps its place", p.stdout)
        self.assertEqual((self.names("after-tip"), self.names()), (["c2x-dev-a.cmd"], ["c2x-dev-b.cmd"]))


if __name__ == "__main__":
    unittest.main()
