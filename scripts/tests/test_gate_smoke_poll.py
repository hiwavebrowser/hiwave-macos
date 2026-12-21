#!/usr/bin/env python3
"""scripts/gate/smoke_poll.py: the pre-merge smoke's per-PR trigger (one poll per launchd run).

It queues one smoke lane job per new head of an open, non-draft, same-repository PR with no `aftermath-smoke`
status, newest first, up to the cap; a newer head replaces its PR's job still waiting in the queue. Also: smoke.py
--remove-after deletes a run's own checkout, target and tool copy after its last phase.

Pure Python standard library plus bash (script-guards CI lane).
Run: python3 scripts/tests/test_gate_smoke_poll.py
"""
import argparse
import fcntl
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "scripts" / "gate"))
import smoke  # noqa: E402
import smoke_poll as sp  # noqa: E402

A = "a" * 40
B = "b" * 40
C = "c" * 40


def pr(n, sha, draft=False, fork=False, labels=(), updated="2026-12-21T08:00:00Z"):
    return {"number": n, "sha": sha, "draft": draft, "fork": fork, "labels": list(labels), "updated": updated}


class Plan(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="smoke_poll_"))
        (self.tmp / "lanes" / "running").mkdir(parents=True)

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def waiting(self, n, sha):
        f = self.tmp / "lanes" / (sp.job_name(n, sha) + ".cmd")
        f.write_text("x --sha %s\n" % sha)
        return f

    def test_drafts_forks_no_check_and_heads_with_a_status_are_skipped(self):
        prs = [pr(1, A, draft=True), pr(2, B, fork=True), pr(3, C, labels=["no-check"]), pr(4, A), pr(5, B)]
        queue, drop = sp.plan(prs, lambda sha: sha == A, {}, set(), cap=5)
        self.assertEqual([p["number"] for p in queue], [5])
        self.assertEqual(drop, [])

    def test_the_cap_counts_jobs_queued_and_running(self):
        (self.tmp / "lanes" / "running" / (sp.job_name(9, C) + ".cmd")).write_text("")
        waiting, running = sp.ours(self.tmp)
        queue, _ = sp.plan([pr(1, A), pr(2, B)], lambda sha: False, waiting, running, cap=2)
        self.assertEqual([p["number"] for p in queue], [1])   # one slot left; PR 2 waits for the next poll

    def test_a_newer_head_replaces_its_prs_waiting_job(self):
        old = self.waiting(7, A)
        waiting, running = sp.ours(self.tmp)
        queue, drop = sp.plan([pr(7, B)], lambda sha: False, waiting, running, cap=1)
        self.assertEqual(([p["sha"] for p in queue], drop), ([B], [old]))

    def test_a_head_already_queued_or_running_is_not_queued_again(self):
        self.waiting(7, A)
        (self.tmp / "lanes" / "running" / (sp.job_name(8, B) + ".cmd")).write_text("")
        waiting, running = sp.ours(self.tmp)
        queue, drop = sp.plan([pr(7, A), pr(8, B)], lambda sha: False, waiting, running, cap=5)
        self.assertEqual((queue, drop), ([], []))

    def test_other_smk_jobs_are_not_this_pollers(self):
        (self.tmp / "lanes" / "smk-pr2107.cmd").write_text("")   # a hand-queued trial
        (self.tmp / "lanes" / "running" / "smk-pr2113.cmd").write_text("")
        self.assertEqual(sp.ours(self.tmp), ({}, set()))

    def test_the_job_is_valid_bash_and_cleans_up_after_itself(self):
        body = sp.job_body(2107, A, B, post=True)
        self.assertEqual(subprocess.run(["bash", "-n"], input=body, text=True).returncode, 0)
        for want in ("--sha " + A, "checkout -q --detach " + B, " --post", '--remove-after "$J-wt"',
                     '--remove-after "$J-target"', '--remove-after "$J-tool"'):
            self.assertIn(want, body)


class Poll(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="smoke_poll_"))
        (self.tmp / "q" / "lanes" / "running").mkdir(parents=True)
        self.env = {k: os.environ.get(k) for k in ("GATE_QUEUE_DIR", "GATE_STATE_DIR")}
        os.environ.update(GATE_QUEUE_DIR=str(self.tmp / "q"), GATE_STATE_DIR=str(self.tmp))
        self.statuses = {}

    def tearDown(self):
        for k, v in self.env.items():
            os.environ.pop(k, None) if v is None else os.environ.__setitem__(k, v)
        sp.DISK_FLOOR_GB = 170
        shutil.rmtree(self.tmp, ignore_errors=True)

    def gh(self, path):
        if "/pulls?" in path:
            return [{"number": 11, "draft": False, "labels": [], "updated_at": "2026-12-21T08:00:00Z",
                     "head": {"sha": A, "repo": {"full_name": sp.REPO_SLUG}}},
                    {"number": 12, "draft": False, "labels": [], "updated_at": "2026-12-21T07:00:00Z",
                     "head": {"sha": B, "repo": {"full_name": "someone/fork"}}}]
        if "/statuses" in path:
            return self.statuses.get(path.split("/commits/")[1].split("/")[0], [])
        raise AssertionError(path)

    def test_a_poll_queues_the_new_same_repo_head_only(self):
        sp.DISK_FLOOR_GB = 0
        sp.poll(post=False, dry=False, gh=self.gh, develop=C)
        self.assertEqual(sorted(f.name for f in (self.tmp / "q" / "lanes").iterdir() if f.is_file()),
                         [sp.job_name(11, A) + ".cmd"])

    def test_a_head_with_a_status_is_left_alone(self):
        sp.DISK_FLOOR_GB = 0
        self.statuses[A] = [{"context": sp.CONTEXT, "state": "success"}]
        sp.poll(post=False, dry=False, gh=self.gh, develop=C)
        self.assertEqual([f for f in (self.tmp / "q" / "lanes").iterdir() if f.is_file()], [])

    def test_under_the_disk_floor_nothing_is_queued(self):
        sp.DISK_FLOOR_GB = 10 ** 9
        sp.poll(post=False, dry=False, gh=self.gh, develop=C)
        self.assertEqual([f for f in (self.tmp / "q" / "lanes").iterdir() if f.is_file()], [])

    def test_a_poll_already_running_makes_the_next_exit_at_once(self):
        lock = open(self.tmp / "smoke_poll.lock", "w")
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        try:
            real = sp.poll
            sp.poll = lambda *a, **k: self.fail("polled while another poll held the lock")
            try:
                self.assertEqual(sp.main([]), 0)
            finally:
                sp.poll = real
        finally:
            lock.close()


class RemoveAfter(unittest.TestCase):
    def test_the_last_phase_removes_the_runs_own_paths_and_a_queued_window_keeps_them(self):
        with tempfile.TemporaryDirectory() as t:
            d = Path(t) / "wt"
            for window in (False, True):
                d.mkdir()
                a = argparse.Namespace(cmd="lane", post=False, remove_after=[str(d)])

                def phase(a, window=window):
                    a.window_queued = window
                    return 0
                self.assertEqual(smoke.guarded(phase, a), 0)
                self.assertEqual(d.exists(), window, "window queued: %s" % window)
                shutil.rmtree(d, ignore_errors=True)


if __name__ == "__main__":
    unittest.main()
