#!/usr/bin/env python3
"""The lanes runner's guard (scripts/gate/job_guard.py): a job whose process tree holds too much memory is ended and its log
says so; a silent one is named once and goes on. Run: python3 scripts/tests/test_job_guard.py"""
import os
import signal
import subprocess
import sys
import time
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_lanes_survive import Bed, has_loadavg  # noqa: E402

# A grandchild of the job holds 1.5 GB and ignores SIGTERM; its pid goes to $HOG.
HOG = """/bin/bash -c 'python3 -c "
import os, signal, time
signal.signal(signal.SIGTERM, signal.SIG_IGN)
b = bytearray(os.urandom(1 << 20)) * 1500
open(os.environ[\\"HOG\\"], \\"w\\").write(str(os.getpid()))
time.sleep(120)"; true'
echo went on"""


def alive(pid):
    return subprocess.run(["ps", "-o", "stat=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()[:1] not in ("", "Z")


@unittest.skipUnless(has_loadavg() and sys.platform == "darwin", "reads macOS process footprints")
class Guard(Bed):
    lanes = "2"

    def setUp(self):
        super().setUp()
        self.hog = self.tmp / "hog"
        self.env["HOG"] = str(self.hog)

    def text(self, name):
        return (self.done / (name + ".log")).read_text()

    def test_a_job_that_holds_too_much_is_ended_with_its_tree_and_the_other_goes_on(self):
        self.limits(LANES_JOB_MAX_GB=1)
        self.job("small", 'until [ -e "$HOG.go" ]; do sleep 0.1; done', age=9)
        self.job("big", HOG)
        self.start()
        self.until(lambda: self.exit_of("big"), 60)
        self.assertEqual(self.exit_of("big"), "143")
        self.assertRegex(self.text("big"), r"GUARD ended this job: its processes held 1\.\d GB of memory, more than LANES_JOB_MAX_GB \(1\); most: \S*[Pp]ython\S* 1\.\d GB")
        self.assertNotIn("went on", self.text("big"))
        self.assertFalse(alive(int(self.hog.read_text())))
        self.assertIn("guard: ended big: ", self.log())
        self.assertTrue((self.run_ / "small.pid").exists())
        Path(str(self.hog) + ".go").write_text("")
        self.until(lambda: self.exit_of("small") == "0")
        self.assertNotIn("GUARD", self.text("small"))

    def test_a_job_an_earlier_runner_started_is_ended_too(self):
        self.job("big", HOG)
        first = self.start()
        self.until(self.hog.exists)
        first.send_signal(signal.SIGTERM)
        first.wait(20)
        self.limits(LANES_JOB_MAX_GB=1)
        self.start()
        self.until(lambda: self.exit_of("big") == "143", 60)
        self.assertIn("GUARD ended this job", self.text("big"))

    def test_a_pid_that_is_another_process_by_now_is_left_alone(self):
        self.limits(LANES_JOB_MAX_GB=0)   # everything is too much
        other = subprocess.Popen(["bash", "-c", "sleep 60 & wait; exit 7"], start_new_session=True)
        self.addCleanup(lambda: (os.killpg(other.pid, signal.SIGKILL), other.wait()))
        self.until(lambda: subprocess.run(["pgrep", "-P", str(other.pid)], capture_output=True).returncode == 0)
        (self.run_ / "gone.cmd").write_text("")
        (self.run_ / "gone.pid").write_text("1 %d\n" % other.pid)
        (self.done / "gone.log").write_text("")
        r = subprocess.run([sys.executable, str(Path(__file__).resolve().parents[1] / "gate/job_guard.py"), str(self.run_), str(self.done)],
                           env={**self.env, "LANES_JOB_MAX_GB": "0", "LANES_QUIET_MIN": "15"}, capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))
        time.sleep(1)
        self.assertIsNone(other.poll())   # its child was not ended either

    def test_a_silent_job_is_named_once_for_each_silence_and_goes_on(self):
        self.limits(LANES_QUIET_MIN=15)
        self.job("still", 'until [ -e "$HOG.say" ]; do sleep 0.1; done; echo a line; until [ -e "$HOG.go" ]; do sleep 0.1; done')
        self.start()
        self.until(lambda: "] run still" in self.log())
        log, note = self.done / "still.log", "guard: quiet: still has written nothing to its log for 15 min"

        def age():
            t = time.time() - 15 * 60 - 5
            os.utime(log, (t, t))
        time.sleep(6)
        self.assertNotIn("quiet", self.log())
        age()
        self.until(lambda: note in self.log())
        time.sleep(11)   # two more looks
        self.assertEqual(self.log().count(note), 1)
        Path(str(self.hog) + ".say").write_text("")
        self.until(lambda: "a line" in log.read_text())
        age()
        self.until(lambda: self.log().count(note) == 2)
        Path(str(self.hog) + ".go").write_text("")
        self.until(lambda: self.exit_of("still") == "0")
        self.assertEqual([f.name for f in self.run_.iterdir()], [])


if __name__ == "__main__":
    unittest.main()
