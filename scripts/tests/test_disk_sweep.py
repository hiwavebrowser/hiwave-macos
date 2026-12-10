#!/usr/bin/env python3
"""DISK-SWEEP: scripts/maint/disk_sweep.sh on a temp-dir fixture (no real home, no real store).

Covers: stale targets deleted, fresh ones kept; the keep-list; a busy worktree (a live process's
cwd inside it); grok depth <= 4; clean idle worktrees removed, dirty ones kept and listed; the
gate store's heavy run subdirs deleted after 7 days, light files kept, and a batch a running gate
job names never touched; --dry-run deletes nothing; a root that resolves to / or the home dir is
refused; the free-space floor alert.

  python3 scripts/tests/test_disk_sweep.py
"""
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
SCRIPT = REPO / "scripts" / "maint" / "disk_sweep.sh"
DAY = 86400


def age(path, seconds):
    """Set the mtime of `path` and everything under it `seconds` in the past."""
    t = time.time() - seconds
    for root, dirs, files in os.walk(path):
        for name in files + dirs:
            os.utime(os.path.join(root, name), (t, t), follow_symlinks=False)
    os.utime(path, (t, t))


def make_target(owner, seconds_old):
    t = owner / "target" / "debug" / "deps"
    t.mkdir(parents=True)
    (t / "big.rlib").write_bytes(b"x" * 4096)
    age(owner / "target", seconds_old)
    return owner / "target"


def git(*args, cwd):
    subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True,
                   env={**os.environ, "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@t.invalid",
                        "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@t.invalid"})


class Fixture:
    def __init__(self, d):
        self.home = Path(d) / "home"
        self.wt = self.home / "Repos" / ".worktrees"
        self.grok = self.home / "grok"
        self.c2x = self.home / "c2x"
        self.store = self.home / "store"
        self.queue = self.home / "queue"
        self.log = self.home / "sweep.log"
        for p in (self.wt, self.grok, self.c2x, self.store / "runs", self.queue / "lanes" / "running"):
            p.mkdir(parents=True)
        # Build targets.
        self.stale = make_target(self.wt / "old-task", 2 * DAY)
        self.fresh = make_target(self.wt / "fresh-task", 60)
        self.seed = make_target(self.wt / "_seed", 2 * DAY)
        self.busy = make_target(self.wt / "busy-task", 2 * DAY)
        self.grok_stale = make_target(self.grok / "zeuzgb" / "exp1", 2 * DAY)
        self.grok_deep = make_target(self.grok / "a" / "b" / "c" / "d", 2 * DAY)  # target at depth 5
        self.c2x_kept = make_target(self.c2x / "arm-dev", 2 * DAY)
        self.c2x_stale = make_target(self.c2x / "arm-head", 2 * DAY)
        for owner in ("old-task", "fresh-task", "_seed", "busy-task"):
            (self.wt / owner / "README").write_text("x")
        # Worktrees of a repo.
        self.main = self.home / "Repos" / "main"
        self.main.mkdir(parents=True)
        git("init", "-q", "-b", "develop", cwd=self.main)
        (self.main / "f.txt").write_text("a\n")
        git("add", "f.txt", cwd=self.main)
        git("commit", "-q", "-m", "init", cwd=self.main)
        self.clean_old = self.wt / "wt-clean-old"
        self.dirty_old = self.wt / "wt-dirty-old"
        self.clean_new = self.wt / "wt-clean-new"
        for w in (self.clean_old, self.dirty_old, self.clean_new):
            git("worktree", "add", "-q", "--detach", str(w), cwd=self.main)
        (self.dirty_old / "f.txt").write_text("changed\n")
        age(self.clean_old, 8 * DAY)
        age(self.dirty_old, 8 * DAY)
        # Gate store runs.
        runs = self.store / "runs"
        self.run_old = runs / "batch100"
        self.run_live = runs / "batch207-try1-merge"
        self.run_new = runs / "batch205"
        for r in (self.run_old, self.run_live, self.run_new):
            for sub in ("bins", "rs-pair", "ab", "camp", "board-a-work", "logs"):
                (r / sub).mkdir(parents=True)
                (r / sub / "f").write_bytes(b"y" * 4096)
            (r / "state.json").write_text("{}")
            (r / "times.txt").write_text("t")
            (r / "batch.toml").write_text("")
            (r / "results.json").write_text("{}")
        age(self.run_old, 8 * DAY)
        age(self.run_live, 8 * DAY)
        # The gate runner's current job names batch 207.
        (self.queue / "a-gate207.cmd").write_text("python3 scripts/gate/gate.py run batch207 --store x\n")

    def env(self, **extra):
        e = {**os.environ, "HOME": str(self.home), "DISK_SWEEP_WORKTREES": str(self.wt),
             "DISK_SWEEP_GROK": str(self.grok), "DISK_SWEEP_C2X": str(self.c2x),
             "HIWAVE_GATE_STORE": str(self.store), "GATE_QUEUE_DIR": str(self.queue),
             "DISK_SWEEP_LOG": str(self.log), "DISK_SWEEP_FLOOR_GB": "0",
             "DISK_SWEEP_ALERT_CMD": "true"}
        e.update(extra)
        return e


def sweep(fx, *args, **env):
    return subprocess.run(["bash", str(SCRIPT), *args], env=fx.env(**env), capture_output=True, text=True,
                          timeout=120, cwd="/")


class DiskSweep(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="disk-sweep-test-")
        self.fx = Fixture(self.tmp)
        # A live process whose cwd is inside busy-task.
        self.busy_proc = subprocess.Popen(["sleep", "60"], cwd=str(self.fx.wt / "busy-task"))

    def tearDown(self):
        self.busy_proc.kill()  # our own child, by PID
        self.busy_proc.wait()
        shutil.rmtree(self.tmp, ignore_errors=True)

    def test_a_sweep(self):
        fx = self.fx
        r = sweep(fx)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        # Targets.
        self.assertFalse(fx.stale.exists(), "a target idle 2 days is deleted")
        self.assertTrue(fx.fresh.exists(), "a target written a minute ago is kept")
        self.assertTrue(fx.seed.exists(), "_seed is on the keep-list")
        self.assertTrue(fx.busy.exists(), "a live process's cwd is inside busy-task")
        self.assertFalse(fx.grok_stale.exists())
        self.assertTrue(fx.grok_deep.exists(), "grok targets deeper than 4 levels are not searched")
        self.assertTrue(fx.c2x_kept.exists(), "arm-dev is the c2x arm in use (keep-list)")
        self.assertFalse(fx.c2x_stale.exists())
        self.assertTrue((fx.wt / "old-task" / "README").exists(), "only the target goes")
        # Worktrees.
        self.assertFalse(fx.clean_old.exists(), "a clean worktree idle 8 days with no target is removed")
        self.assertTrue(fx.dirty_old.exists(), "a dirty worktree is never touched")
        self.assertTrue(fx.clean_new.exists(), "a worktree used today stays")
        log = fx.log.read_text()
        self.assertIn("DIRTY", log)
        self.assertIn(str(fx.dirty_old), log)
        listed = subprocess.run(["git", "worktree", "list"], cwd=fx.main, capture_output=True, text=True).stdout
        self.assertNotIn(str(fx.clean_old), listed, "removed with git worktree remove")
        # Gate store.
        for sub in ("bins", "rs-pair", "ab", "camp", "board-a-work"):
            self.assertFalse((fx.run_old / sub).exists(), sub)
            self.assertTrue((fx.run_live / sub).exists(), "the running gate's batch is never touched: " + sub)
            self.assertTrue((fx.run_new / sub).exists(), "a run under 7 days old stays: " + sub)
        for keep in ("logs", "state.json", "times.txt", "batch.toml", "results.json"):
            self.assertTrue((fx.run_old / keep).exists(), keep)
        # Every deletion is logged with its size.
        self.assertRegex(log, r"DELETE .*target .*KB .*old-task/target")

    def test_the_keep_list_is_found_when_run_by_a_relative_path(self):
        # Found by the first MacBook dry run: the script changed to / before finding its own
        # folder, so a relative invocation read no keep-list and would have deleted _seed/target.
        fx = self.fx
        r = subprocess.run(["bash", "scripts/maint/disk_sweep.sh"], env=fx.env(), capture_output=True, text=True,
                           timeout=120, cwd=str(REPO))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertTrue(fx.seed.exists())
        self.assertTrue(fx.c2x_kept.exists())

    def test_a_missing_keep_list_is_refused(self):
        fx = self.fx
        r = sweep(fx, DISK_SWEEP_KEEP=str(fx.home / "no-such.keep"))
        self.assertNotEqual(r.returncode, 0)
        self.assertTrue(fx.seed.exists() and fx.stale.exists(), "nothing deleted")

    def test_dry_run_deletes_nothing(self):
        fx = self.fx
        r = sweep(fx, "--dry-run")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        for p in (fx.stale, fx.grok_stale, fx.c2x_stale, fx.clean_old, fx.run_old / "bins"):
            self.assertTrue(p.exists(), p)
        self.assertIn("WOULD", r.stdout)
        self.assertIn(str(fx.stale), r.stdout)

    def test_a_root_at_home_or_slash_is_refused(self):
        fx = self.fx
        for bad in (str(fx.home), "/", str(fx.home) + "/."):
            r = sweep(fx, DISK_SWEEP_GROK=bad)
            self.assertNotEqual(r.returncode, 0, bad)
            self.assertIn("refus", (r.stdout + r.stderr).lower())
        self.assertTrue(fx.stale.exists(), "a refused run deletes nothing at all")

    def test_free_space_under_the_floor_posts_one_alert(self):
        fx = self.fx
        marker = Path(self.tmp) / "alerts"
        cmd = "sh -c 'echo \"$*\" >> %s' alert" % marker
        r = sweep(fx, DISK_SWEEP_FLOOR_GB="100000000", DISK_SWEEP_ALERT_CMD=cmd)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        r = sweep(fx, DISK_SWEEP_FLOOR_GB="100000000", DISK_SWEEP_ALERT_CMD=cmd)
        self.assertEqual(len(marker.read_text().splitlines()), 1, "one alert, not one per run")
        self.assertIn("free", marker.read_text().lower())


if __name__ == "__main__":
    unittest.main()
