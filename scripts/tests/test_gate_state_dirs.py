#!/usr/bin/env python3
"""GATE-STATE-RELOCATE (Pete 2026-12-09: "the tool was cluttering the home folder"): the Aftermath serial runner
(scripts/gate/aftermath_runner.sh) and the lanes runner (scripts/gate/aftermath_lanes.sh) read and write only under
$GATE_QUEUE_DIR and $GATE_ARTIFACT_DIR, which default to ~/repos/gate-state/{queue,artifacts}. Nothing else may
appear in $HOME.

Each case starts a runner with a throwaway HOME, drops one job that writes into $GATE_ARTIFACT_DIR, waits for its
EXIT line, stops the runner (SIGTERM), then lists every file under HOME (and under an explicit state dir).

Pure Python standard library only (script-guards CI lane).
Run: python3 scripts/tests/test_gate_state_dirs.py
"""
import os
import shutil
import signal
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

GATE = Path(__file__).resolve().parents[1] / "gate"
RUNNER = GATE / "aftermath_runner.sh"
LANES = GATE / "aftermath_lanes.sh"
JOB = 'echo "job ran"\necho made > "$GATE_ARTIFACT_DIR/made-by-job.txt"\n'


def files_under(root):
    return sorted(str(p.relative_to(root)) for p in Path(root).rglob("*") if p.is_file())


def has_loadavg():
    try:
        return subprocess.run(["sysctl", "-n", "vm.loadavg"], capture_output=True).returncode == 0
    except FileNotFoundError:
        return False


class RunnerCase(unittest.TestCase):
    script = RUNNER
    sub = ""             # queue subdir the runner takes jobs from ("" serial, "lanes" for the lanes runner)

    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="gate_state_"))
        self.home = self.tmp / "home"
        self.home.mkdir()

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def run_one_job(self, env_extra):
        env = {k: v for k, v in os.environ.items() if not k.startswith("GATE_")}
        env.update(HOME=str(self.home), AFTERMATH_LANES_LOAD="100000", GATE_BUSY_DIR=str(self.tmp / "share"))
        env.update(env_extra)
        state = Path(env.get("GATE_STATE_DIR", self.home / "repos/gate-state"))
        queue = Path(env.get("GATE_QUEUE_DIR", state / "queue"))
        p = subprocess.Popen(["bash", str(self.script)], env=env, cwd=str(self.tmp),
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            qdir = queue / self.sub if self.sub else queue
            deadline = time.time() + 10
            while not qdir.is_dir() and time.time() < deadline:
                time.sleep(0.1)
            self.assertTrue(qdir.is_dir(), "the runner never made its queue dir %s" % qdir)
            (qdir / "j1.cmd.tmp").write_text(JOB)
            os.rename(qdir / "j1.cmd.tmp", qdir / "j1.cmd")
            log = queue / "done/j1.log"
            deadline = time.time() + 30
            while time.time() < deadline and not (log.exists() and "EXIT 0" in log.read_text()):
                time.sleep(0.2)
            self.assertTrue(log.exists() and "EXIT 0" in log.read_text(), "job j1 never finished under %s" % queue)
        finally:
            p.send_signal(signal.SIGTERM)
            p.wait(timeout=10)
        return state, queue

    def test_defaults_put_everything_under_home_repos_gate_state(self):
        state, queue = self.run_one_job({})
        outside = [f for f in files_under(self.home) if not f.startswith("repos/gate-state/")]
        self.assertEqual(outside, [], "files outside ~/repos/gate-state: %s" % outside)
        self.assertTrue((state / "artifacts/made-by-job.txt").exists(), "the job did not get GATE_ARTIFACT_DIR")
        self.assertIn("done/j1.cmd", files_under(queue))

    def test_explicit_dirs_leave_home_empty(self):
        state = self.tmp / "elsewhere"
        _, queue = self.run_one_job({"GATE_STATE_DIR": str(state)})
        self.assertEqual(files_under(self.home), [], "HOME must stay empty with GATE_STATE_DIR set")
        self.assertTrue((state / "artifacts/made-by-job.txt").exists())
        self.assertIn("done/j1.log", files_under(queue))


@unittest.skipUnless(has_loadavg(), "aftermath_lanes.sh reads vm.loadavg (macOS)")
class LanesCase(RunnerCase):
    script = LANES
    sub = "lanes"


if __name__ == "__main__":
    unittest.main()
