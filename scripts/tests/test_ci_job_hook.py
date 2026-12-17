#!/usr/bin/env python3
"""The CI runners' start hook on aftermath (scripts/gate/ci_job_started.sh, deployed as
/Users/Shared/hiwave-ci/job-started.sh for every runner) against the gate's markers (scripts/gate/gate_busy.sh).

- gate.busy (a timed run is going) naming a live process: a new CI job waits, as ci.waiting.*, and starts when
  the marker comes down. A dead holder, or the 45 min cap, lets it start.
- gate.handed (a timed run is waiting for quiet): a new CI job does NOT wait while it is fresh, because the timed
  run is the one waiting for CI.
- Starvation priority (12-17: a timed run sat on gate.handed while CI jobs kept arriving): once gate.handed has
  stood for CI_STARVE_MIN (20) minutes or more, naming a live process, new CI jobs wait too. A job that waits for
  that reason marks itself ci.yield.*, never ci.waiting.* or ci.busy.*, which the gate's quiet check counts as CI,
  so the timed run is not held back by the very job that is making way for it, and it keeps that marker if the
  timed run then takes gate.busy (the gate backs off when it sees ci.waiting.* in its settle).
- The gate side keeps gate.handed's age while it backs off and retries, so one CI job arriving in the settle
  does not reset the 20 minutes.

Pure Python standard library plus bash (script-guards CI lane).
Run: python3 scripts/tests/test_ci_job_hook.py
"""
import os
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
HOOK = ROOT / "scripts" / "gate" / "ci_job_started.sh"
DONE_HOOK = ROOT / "scripts" / "gate" / "ci_job_completed.sh"
GATE_BUSY = ROOT / "scripts" / "gate" / "gate_busy.sh"


class Hook(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)
        self.locks = self.dir / "locks"
        self.locks.mkdir()
        self.holder = subprocess.Popen(["sleep", "300"])
        self.procs = [self.holder]

    def tearDown(self):
        for p in self.procs:
            if p.poll() is None:
                p.kill()
                p.wait()
        self.tmp.cleanup()

    def env(self, **kw):
        env = dict(os.environ)
        env.update(CI_HOOK_DIR=str(self.dir), CI_WAIT_POLL_S="0.2", GITHUB_RUN_ID="7", GITHUB_JOB="build",
                   RUNNER_ROOT=str(self.dir / "actions-runner-9"))
        env.update({k: str(v) for k, v in kw.items()})
        return env

    def mark(self, name, pid=None, age_s=0):
        f = self.dir / name
        f.write_text("c2x dev1 since 2026-12-17 11:56:52 pid %d\n" % (self.holder.pid if pid is None else pid))
        if age_s:
            t = time.time() - age_s
            os.utime(f, (t, t))
        return f

    def dead_pid(self):
        p = subprocess.Popen(["true"])
        p.wait()
        return p.pid

    def start(self, **kw):
        p = subprocess.Popen(["bash", str(HOOK)], env=self.env(**kw), stdout=subprocess.PIPE,
                             stderr=subprocess.STDOUT, text=True)
        self.procs.append(p)
        return p

    def finishes(self, p, within=5.0):
        try:
            p.wait(timeout=within)
        except subprocess.TimeoutExpired:
            return False
        return p.returncode == 0

    def waits(self, p, for_s=1.5):
        time.sleep(for_s)
        return p.poll() is None

    def lock(self, prefix):
        return sorted(f.name for f in self.locks.glob(prefix + "*"))

    def log(self):
        f = self.locks / "waits.log"
        return f.read_text() if f.exists() else ""

    # -- gate.busy: CI waits --------------------------------------------------------------------------------------
    def test_no_markers_starts_at_once_and_holds_ci_busy(self):
        self.assertTrue(self.finishes(self.start(), 3))
        self.assertEqual(self.lock("ci.busy."), ["ci.busy.7.build"])
        self.assertEqual(self.lock("ci.waiting."), [])

    def test_waits_on_a_live_gate_busy_then_starts_when_it_comes_down(self):
        busy = self.mark("gate.busy")
        p = self.start()
        self.assertTrue(self.waits(p), "a CI job must wait while a timed run holds gate.busy")
        self.assertEqual(len(self.lock("ci.waiting.7.build.")), 1)
        self.assertEqual(self.lock("ci.busy."), [])
        busy.unlink()
        self.assertTrue(self.finishes(p))
        self.assertEqual(self.lock("ci.busy."), ["ci.busy.7.build"])
        self.assertEqual(self.lock("ci.waiting."), [])
        self.assertIn("waits for a timed run", self.log())
        self.assertIn("started after waiting", self.log())

    def test_a_dead_gate_busy_holder_does_not_hold_ci(self):
        self.mark("gate.busy", pid=self.dead_pid())
        self.assertTrue(self.finishes(self.start(), 3))

    def test_the_cap_lets_the_job_start_and_logs_it(self):
        self.mark("gate.busy")
        p = self.start(CI_WAIT_CAP_S=1)
        self.assertTrue(self.finishes(p, 5))
        self.assertIn("FORCED", self.log())
        self.assertEqual(self.lock("ci.busy."), ["ci.busy.7.build"])

    # -- gate.handed: CI does not wait while it is fresh -----------------------------------------------------------
    def test_a_fresh_gate_handed_does_not_hold_ci(self):
        self.mark("gate.handed", age_s=60)
        self.assertTrue(self.finishes(self.start(), 3), "CI must not wait on a timed run that is waiting for CI")
        self.assertEqual(self.lock("ci.busy."), ["ci.busy.7.build"])

    def test_just_under_the_starvation_age_does_not_hold_ci(self):
        self.mark("gate.handed", age_s=19 * 60)
        self.assertTrue(self.finishes(self.start(), 3))

    # -- starvation priority ----------------------------------------------------------------------------------------
    def test_a_timed_run_waiting_20_min_holds_new_ci_jobs(self):
        handed = self.mark("gate.handed", age_s=21 * 60)
        p = self.start()
        self.assertTrue(self.waits(p), "after 20 min on gate.handed, new CI jobs must make way")
        self.assertEqual(len(self.lock("ci.yield.7.build.")), 1)
        # what the gate's quiet check counts as CI must be absent, or the timed run waits on its own yielder
        self.assertEqual(self.lock("ci.waiting."), [])
        self.assertEqual(self.lock("ci.busy."), [])
        self.assertIn("yields to a timed run", self.log())
        handed.unlink()
        self.assertTrue(self.finishes(p))
        self.assertEqual(self.lock("ci.yield."), [])
        self.assertEqual(self.lock("ci.busy."), ["ci.busy.7.build"])

    def test_the_starvation_age_is_a_setting(self):
        self.mark("gate.handed", age_s=3 * 60)
        p = self.start(CI_STARVE_MIN=2)
        self.assertTrue(self.waits(p))
        self.assertEqual(len(self.lock("ci.yield.")), 1)

    def test_an_old_gate_handed_with_a_dead_holder_does_not_hold_ci(self):
        self.mark("gate.handed", pid=self.dead_pid(), age_s=90 * 60)
        self.assertTrue(self.finishes(self.start(), 3))

    def test_a_yielder_keeps_its_marker_when_the_timed_run_takes_gate_busy(self):
        handed = self.mark("gate.handed", age_s=21 * 60)
        p = self.start()
        self.assertTrue(self.waits(p))
        busy = self.mark("gate.busy")      # the timed run got its quiet and put gate.busy up ...
        handed.unlink()                    # ... and took gate.handed down
        self.assertTrue(self.waits(p, 1.0), "the timed run is going now: still wait")
        self.assertEqual(self.lock("ci.waiting."), [], "ci.waiting.* in the settle would send the timed run back")
        self.assertEqual(len(self.lock("ci.yield.")), 1)
        busy.unlink()
        self.assertTrue(self.finishes(p))
        self.assertEqual(self.lock("ci.yield."), [])
        self.assertEqual(self.lock("ci.busy."), ["ci.busy.7.build"])

    def test_the_cap_still_applies_to_a_yielder(self):
        self.mark("gate.handed", age_s=21 * 60)
        p = self.start(CI_WAIT_CAP_S=1)
        self.assertTrue(self.finishes(p, 5))
        self.assertIn("FORCED", self.log())
        self.assertEqual(self.lock("ci.yield."), [])

    # -- job completed ---------------------------------------------------------------------------------------------
    def test_job_completed_takes_ci_busy_down(self):
        self.assertTrue(self.finishes(self.start(), 3))
        subprocess.run(["bash", str(DONE_HOOK)], env=self.env(), check=True, timeout=10)
        self.assertEqual(self.lock("ci.busy."), [])


class GateSide(unittest.TestCase):
    """gate_busy.sh: what the timed run counts as CI, and gate.handed's age across a back-off."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)
        (self.dir / "locks").mkdir()
        (self.dir / "gate_busy.env").write_text("")

    def tearDown(self):
        self.tmp.cleanup()

    def sh(self, body):
        env = dict(os.environ)
        env.pop("GATE_BUSY_CI_USER", None)
        env.update(GATE_BUSY_ENV=str(self.dir / "gate_busy.env"), GATE_BUSY_DIR=str(self.dir), HOME=str(self.dir))
        script = '. "%s" >/dev/null 2>&1; %s' % (GATE_BUSY, body)
        return subprocess.run(["bash", "-c", script], env=env, capture_output=True, text=True, timeout=30)

    def test_a_yielding_ci_job_is_not_counted_as_ci_by_the_quiet_check(self):
        (self.dir / "locks" / "ci.yield.7.build.123").write_text("x\n")
        p = self.sh("_gb_any && echo ci || echo quiet; gate_busy_ci_waiting && echo waiting || echo none")
        self.assertEqual(p.stdout.split(), ["quiet", "none"], p.stderr)

    def test_a_waiting_ci_job_is_still_counted(self):
        (self.dir / "locks" / "ci.waiting.7.build.123").write_text("x\n")
        p = self.sh("_gb_any && echo ci || echo quiet")
        self.assertEqual(p.stdout.split(), ["ci"], p.stderr)

    def test_remarking_gate_handed_keeps_its_age(self):
        """gate_timed_begin re-marks gate.handed after a back-off in the settle: that must not reset the clock."""
        h = self.dir / "gate.handed"
        h.write_text("c2x dev1 since 2026-12-17 11:56:52 pid 4242\n")
        t = time.time() - 25 * 60
        os.utime(h, (t, t))
        p = self.sh('GATE_BUSY_HELD=4242 GATE_BUSY_WHAT="c2x dev1"; _gb_mark handed; echo rc=$?')
        self.assertIn("rc=0", p.stdout, p.stderr)
        self.assertEqual(h.read_text(), "c2x dev1 since 2026-12-17 11:56:52 pid 4242\n")
        self.assertLess(abs(h.stat().st_mtime - t), 2, "gate.handed's mtime is the age the CI hook reads")

    def test_marking_gate_handed_for_another_holder_writes_it_fresh(self):
        h = self.dir / "gate.handed"
        h.write_text("old since 2026-12-17 01:00:00 pid 1111\n")
        p = self.sh('GATE_BUSY_HELD=4242 GATE_BUSY_WHAT="c2x dev1"; _gb_mark handed')
        self.assertTrue(h.read_text().endswith(" pid 4242\n"), p.stderr)

    def test_gate_timed_begin_keeps_gate_handed_up_through_the_settle(self):
        """gate.handed comes down only once the run has really started, so a back-off keeps the same file."""
        src = GATE_BUSY.read_text()
        body = src[src.index("gate_timed_begin() {"):]
        body = body[:body.index("\n}\n")]
        settle = body.index('sleep "${GATE_BUSY_SETTLE:-6}"')
        self.assertNotIn("_gb_unmark handed", body[:settle], "handed must not come down before the settle check")
        self.assertIn("_gb_unmark handed", body[settle:])


if __name__ == "__main__":
    unittest.main()
