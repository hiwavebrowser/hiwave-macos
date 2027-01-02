#!/usr/bin/env python3
"""scripts/gate/smoke_poll.py: the pre-merge smoke's per-PR trigger (one poll per launchd run).

It queues one smoke lane job per new head of an open, non-draft, same-repository PR with no `aftermath-smoke`
status, reviewed PRs first, then the longest since a smoke, up to the cap; a newer head replaces its PR's job still waiting in the queue. Also: smoke.py
--remove-after deletes a run's own checkout, target and tool copy after its last phase.

Pure Python standard library plus bash (script-guards CI lane).
Run: python3 scripts/tests/test_gate_smoke_poll.py
"""
import argparse
import fcntl
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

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

    def test_reviewed_prs_first_then_the_longest_since_a_smoke(self):
        prs = [pr(3, A), pr(4, A), pr(5, A, labels=["r2-pass", "r1-clear", "r2-fail"]), pr(7, A, labels=["r1-clear", "r2-pass"]),
               pr(8, A, labels=["r2-pass"])]
        (self.tmp / "done").mkdir()
        (self.tmp / "done" / (sp.job_name(3, B) + ".log")).write_text("")
        last = sp.last_smokes(self.tmp)
        self.assertEqual([p["number"] for p in sorted(prs, key=lambda p: sp.slot_order(p, last))], [7, 8, 4, 5, 3])

    def test_a_pr_with_a_running_job_does_not_take_a_second_slot(self):
        for live in (sp.job_name(1, A), sp.window_name(1, A)):
            queue, drop = sp.plan([pr(1, B), pr(2, C)], lambda sha: False, {}, {live}, cap=3)
            self.assertEqual(([p["number"] for p in queue], drop), ([2], []), live)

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

    def test_over_the_cap_a_new_head_still_takes_its_old_ones_place_and_nothing_else_is_added(self):
        """12 checks waited, put there by hand, with a cap of 10: two of them kept their old heads (#2263, #2123, 2026-12-24)."""
        (self.tmp / "lanes" / "running" / (sp.job_name(9, C) + ".cmd")).write_text("")
        old = [self.waiting(7, A), self.waiting(8, A)]
        waiting, running = sp.ours(self.tmp)   # cap 2, three jobs hold slots: one over
        queue, drop = sp.plan([pr(6, B), pr(7, B), pr(8, B)], lambda sha: False, waiting, running, cap=2)
        self.assertEqual(([(p["number"], p["sha"]) for p in queue], drop), ([(7, B), (8, B)], old))

    def test_a_smoke_waiting_for_its_window_phase_holds_a_slot(self):
        q = self.tmp
        (q / "done").mkdir()
        (q / "smoke5-aaaaaaaa-w.cmd").write_text("")   # queued, or running: the runner runs it in place
        (q / "done" / "smoke6-bbbbbbbb-w.log").write_text("starting\n")   # its log, mid-run
        (q / "smoke6-bbbbbbbb-w.cmd").write_text("")
        (q / "done" / "smoke4-cccccccc-w.cmd").write_text("")   # finished: moved after EXIT
        (q / "done" / "smoke4-cccccccc-w.log").write_text("x\nEXIT 0 2026-12-21 08:00:00\n")
        self.assertEqual(sp.ours(q)[1], {"smoke5-aaaaaaaa-w", "smoke6-bbbbbbbb-w"})
        (q / "smoke7-cccccccc-w2.cmd").write_text("x")   # waiting again for a covered window: it still holds its build and its slot
        self.assertIn("smoke7-cccccccc-w2", sp.ours(q)[1])
        queue, _ = sp.plan([pr(1, A)], lambda sha: False, *sp.ours(q), cap=2)
        self.assertEqual(queue, [])

    def test_a_running_job_whose_pid_is_dead_holds_no_slot(self):
        run = self.tmp / "lanes" / "running"
        p = subprocess.Popen(["true"])
        p.wait()
        (run / (sp.job_name(9, C) + ".cmd")).write_text("")
        (run / (sp.job_name(9, C) + ".pid")).write_text("1 %d" % p.pid)
        (run / (sp.job_name(8, B) + ".cmd")).write_text("")
        (run / (sp.job_name(8, B) + ".pid")).write_text("2 %d" % os.getpid())
        self.assertEqual(sp.ours(self.tmp)[1], {sp.job_name(8, B)})

    def test_every_status_page_is_read(self):
        other = [{"context": "ci-%d" % i, "state": "success"} for i in range(100)]
        pages = {1: other, 2: [{"context": sp.CONTEXT, "state": "pending"}]}
        gh = lambda path: {"statuses": pages.get(int(path.rsplit("page=", 1)[1]), [])}
        self.assertEqual(sp.status_of(A, gh)["state"], "pending")
        self.assertIsNone(sp.status_of(A, lambda path: {"statuses": other if path.endswith("page=1") else []}))

    def test_a_job_that_cannot_start_posts_error_before_it_exits(self):
        home = self.tmp / "home"   # the clone source does not exist: the clone fails
        gh = home / ".venvs/gate/bin/gh"
        gh.parent.mkdir(parents=True)
        gh.write_text('#!/bin/bash\necho "$@" >> %s\n' % (self.tmp / "gh.log"))
        gh.chmod(0o755)
        (self.tmp / "art").mkdir()
        env = dict(os.environ, HOME=str(home), GATE_ARTIFACT_DIR=str(self.tmp / "art"), LANE_SLOT="1")
        body = sp.job_body(2107, A, B, post=True, source=str(self.tmp / "no-such-checkout"))
        r = subprocess.run(["bash", "-c", body], env=env, capture_output=True, text=True)
        self.assertEqual(r.returncode, 4, r.stderr)
        self.assertIn("smoke job could not start: clone", r.stdout)
        posted = (self.tmp / "gh.log").read_text()
        self.assertIn("statuses/%s" % A, posted)
        self.assertIn("state=error", posted)
        self.assertIn("description=smoke job could not start: clone", posted)
        self.assertEqual(sorted(p.name for p in (self.tmp / "art").iterdir()), [])

    def test_jobs_clone_from_the_pollers_own_checkout_only(self):
        os.environ.pop("SMOKE_POLL_SOURCE", None)
        body = sp.job_body(2107, A, B, post=False)
        self.assertIn("git clone -q --no-checkout %s " % REPO, body)
        self.assertNotIn("repos/hiwave-macos", body)
        other = self.tmp / "gate-tools"
        (other / ".git").mkdir(parents=True)
        os.environ["SMOKE_POLL_SOURCE"] = str(other)
        try:
            self.assertIn("git clone -q --no-checkout %s " % other, sp.job_body(2107, A, B, post=False))
        finally:
            os.environ.pop("SMOKE_POLL_SOURCE")

    def test_a_relative_bare_or_gate_checkout_source_is_refused(self):
        gate = self.tmp / "gate"
        (gate / ".git").mkdir(parents=True)
        (self.tmp / "x").mkdir()
        keep = {k: os.environ.get(k) for k in ("SMOKE_POLL_SOURCE", "GATE_CHECKOUT")}
        self.addCleanup(lambda: [os.environ.pop(k, None) if v is None else os.environ.__setitem__(k, v)
                                 for k, v in keep.items()])
        os.environ["GATE_CHECKOUT"] = str(gate)
        for src, why in (("repos/gate-tools", "not an absolute path"), (str(self.tmp), "holds no git repo"),
                         (str(gate), "is the gate's checkout"), (str(self.tmp / "x" / ".." / "gate"), "is the gate's checkout")):
            os.environ["SMOKE_POLL_SOURCE"] = src
            with self.assertRaises(ValueError, msg=src) as e:
                sp.clone_source()
            self.assertIn(why, str(e.exception))
        os.environ["SMOKE_POLL_SOURCE"] = str(gate)   # a poll then queues nothing
        q = self.tmp / "q"
        (q / "lanes").mkdir(parents=True)
        os.environ["GATE_QUEUE_DIR"] = str(q)
        self.addCleanup(lambda: os.environ.pop("GATE_QUEUE_DIR", None))
        self.assertEqual(sp.poll(post=False, dry=False, gh=lambda p: self.fail("polled GitHub")), 2)
        self.assertEqual(list((q / "lanes").iterdir()), [])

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
        self.env = {k: os.environ.get(k) for k in ("GATE_QUEUE_DIR", "GATE_STATE_DIR", "GATE_CHECKOUT")}
        os.environ.update(GATE_QUEUE_DIR=str(self.tmp / "q"), GATE_STATE_DIR=str(self.tmp),
                          GATE_CHECKOUT=str(self.tmp / "gate"))   # whatever checkout runs the tests is not the gate's
        self.statuses = {}

    def tearDown(self):
        for k, v in self.env.items():
            os.environ.pop(k, None) if v is None else os.environ.__setitem__(k, v)
        sp.limits.get = lambda key: 170
        shutil.rmtree(self.tmp, ignore_errors=True)

    def gh(self, path):
        if "/pulls?" in path:
            return [{"number": 11, "draft": False, "labels": [], "updated_at": "2026-12-21T08:00:00Z",
                     "head": {"sha": A, "repo": {"full_name": sp.REPO_SLUG}}},
                    {"number": 12, "draft": False, "labels": [], "updated_at": "2026-12-21T07:00:00Z",
                     "head": {"sha": B, "repo": {"full_name": "someone/fork"}}}]
        if "/status?" in path:
            return {"statuses": self.statuses.get(path.split("/commits/")[1].split("/")[0], [])}
        raise AssertionError(path)

    def test_a_poll_queues_the_new_same_repo_head_only(self):
        sp.limits.get = lambda key: 0
        sp.poll(post=False, dry=False, gh=self.gh, develop=C)
        self.assertEqual(sorted(f.name for f in (self.tmp / "q" / "lanes").iterdir() if f.is_file()),
                         [sp.job_name(11, A) + ".cmd"])

    def test_only_a_poll_that_acts_marks_old_heads_and_a_failure_there_stops_no_check(self):
        sp.limits.get = lambda key: 0
        seen = []
        self.posted()
        real = sp.cleanup.mark_old_heads, sp.cleanup.sweep_early
        self.addCleanup(lambda: (setattr(sp.cleanup, "mark_old_heads", real[0]), setattr(sp.cleanup, "sweep_early", real[1])))
        sp.cleanup.mark_old_heads = seen.append

        def broken():
            raise OSError("no disk")
        sp.cleanup.sweep_early = broken
        sp.poll(post=False, dry=False, gh=self.gh, develop=C)
        sp.poll(post=True, dry=True, gh=self.gh, develop=C)
        self.assertEqual(seen, [])
        (self.tmp / "q" / "lanes" / (sp.job_name(11, A) + ".cmd")).unlink()
        sp.poll(post=True, dry=False, gh=self.gh, develop=C)
        self.assertEqual(seen, [{11: A, 12: B}])   # a fork's PR too: its number is open
        self.assertTrue((self.tmp / "q" / "lanes" / (sp.job_name(11, A) + ".cmd")).exists())

    def test_a_head_with_a_status_is_left_alone(self):
        sp.limits.get = lambda key: 0
        self.statuses[A] = [{"context": sp.CONTEXT, "state": "success"}]
        sp.poll(post=False, dry=False, gh=self.gh, develop=C)
        self.assertEqual([f for f in (self.tmp / "q" / "lanes").iterdir() if f.is_file()], [])

    def test_under_the_disk_floor_nothing_is_queued(self):
        sp.limits.get = lambda key: 10 ** 9
        sp.poll(post=False, dry=False, gh=self.gh, develop=C)
        self.assertEqual([f for f in (self.tmp / "q" / "lanes").iterdir() if f.is_file()], [])

    def posted(self):
        got = []
        real = sp.post_status
        sp.post_status = lambda sha, state, desc, enabled: got.append((sha, state, desc))
        self.addCleanup(lambda: setattr(sp, "post_status", real))
        return got

    def test_a_pending_with_no_live_job_behind_it_is_swept_to_error(self):
        sp.limits.get = lambda key: 10 ** 9   # the sweep runs even when nothing can be queued
        got = self.posted()
        q = self.tmp / "q"
        (q / "done").mkdir()
        self.statuses[A] = [{"context": sp.CONTEXT, "state": "pending", "updated_at": "2026-12-21T08:00:00Z"}]
        now = sp.calendar.timegm((2026, 12, 21, 10, 0, 0, 0, 0, 0))
        sp.poll(post=False, dry=False, gh=self.gh, develop=C, now=now)
        self.assertEqual(got, [])   # this poller never ran a job for it: not ours to sweep
        (q / "done" / (sp.job_name(11, A) + ".log")).write_text("EXIT 143 2026-12-21 08:30:00\n")
        (q / "lanes" / "running" / (sp.job_name(11, A) + ".cmd")).write_text("")   # but its job is still live
        sp.poll(post=False, dry=False, gh=self.gh, develop=C, now=now)
        self.assertEqual(got, [])
        (q / "lanes" / "running" / (sp.job_name(11, A) + ".cmd")).unlink()
        sp.poll(post=False, dry=False, gh=self.gh, develop=C, now=sp.calendar.timegm((2026, 12, 21, 8, 5, 0, 0, 0, 0)))
        self.assertEqual(got, [])   # too recent
        sp.poll(post=False, dry=False, gh=self.gh, develop=C, now=now)
        self.assertEqual([(sha, state) for sha, state, _ in got], [(A, "error")])

    def test_the_job_of_a_live_group_stands_for_its_members_own(self):
        """On 2026-12-23 two members of a running group got "smoke job lost": their own checks had run before."""
        sp.limits.get = lambda key: 10 ** 9
        got, q = self.posted(), self.tmp / "q"
        (q / "done").mkdir()
        (self.tmp / "groups").mkdir()
        (self.tmp / "groups/g1.json").write_text(json.dumps({"name": "g1", "members": [{"pr": 11, "kind": "full", "head": A}, {"pr": 13, "kind": "full", "head": C}]}))
        own = q / "lanes" / (sp.job_name(11, A) + ".cmd.grouped")
        now = sp.calendar.timegm((2026, 12, 21, 10, 0, 0, 0, 0, 0))
        dead = subprocess.Popen(["true"])
        dead.wait()

        def poll(said):
            got.clear()
            self.statuses[A] = [{"context": sp.CONTEXT, "state": "pending", "description": said, "updated_at": "2026-12-21T08:00:00Z"}]
            sp.poll(post=False, dry=False, gh=self.gh, develop=C, now=now)
            return [(sha, state, desc) for sha, state, desc in got]
        for ran_before in (False, True):
            if ran_before:
                (q / "done" / (sp.job_name(11, A) + ".log")).write_text("EXIT 1\n")
            for job in ("lanes/smk-g1-aaaaaaaa.cmd", "lanes/running/smk-g1-aaaaaaaa.cmd", "lanes/running/smokeg1-aaaaaaaa-bbbbbbbb-rustkit-engine-s1.cmd",
                        "lanes/smk-g1-aaaaaaaa-find.cmd", "smokeg1-aaaaaaaa-w.cmd", "lanes/smk-g1b-aaaaaaaa.cmd"):
                (q / job).write_text("")
                for said in ("queued on aftermath in group g1: #11 #13", "g1, 2 members: running: build and suites", "queued on aftermath"):
                    self.assertEqual(poll(said), [], (job, said, ran_before))
                (q / job).unlink()
        # a reboot leaves the job in running/ with a dead pid: the lane runner queues it again, so it is not gone yet
        left = [q / "lanes/running/smk-g1-aaaaaaaa.cmd", q / "lanes/running/smk-g1-aaaaaaaa.pid"]
        left[0].write_text("")
        left[1].write_text("1 %d\n" % dead.pid)
        own.write_text("x")
        self.assertEqual((poll("g1, 2 members: running: build and suites"), own.exists()), ([], True))
        for f in left:
            f.unlink()
        # the job is gone: the member's own check goes back to the queue, or the head says that it has none
        self.assertEqual(poll("g1, 2 members: running: build and suites"), [(A, "pending", "own check queued again; the job of g1 is gone")])
        self.assertEqual((own.exists(), own.with_suffix("").exists()), (False, True))
        own.with_suffix("").unlink()
        self.assertEqual(poll("queued on aftermath in group g1: #11 #13"), [(A, "error", "not checked, queue it by itself: the job of g1 is gone")])
        self.assertEqual([(state, desc[:14]) for _, state, desc in poll("queued on aftermath")], [("error", "smoke job lost")])   # its own check, as before

    def test_a_held_job_waits_for_six_hours_and_is_lost_then(self):
        """Someone set it aside as .cmd.held (2026-12-24: the poll took a held group for lost after 15 min)."""
        sp.limits.get = lambda key: 10 ** 9
        got, q = self.posted(), self.tmp / "q"
        (q / "done").mkdir()
        (self.tmp / "groups").mkdir()
        (self.tmp / "groups/g1.json").write_text(json.dumps({"name": "g1", "members": [{"pr": 11, "kind": "full", "head": A}]}))
        clock, said = sp.time.time, []

        def poll(desc, hours):
            got.clear()
            said.clear()
            self.statuses[A] = [{"context": sp.CONTEXT, "state": "pending", "description": desc, "updated_at": "2026-12-21T08:00:00Z"}]
            with mock.patch.object(sp.time, "time", lambda: clock() + hours * 3600), mock.patch.object(sp, "say", said.append):
                sp.poll(post=False, dry=False, gh=self.gh, develop=C, now=sp.calendar.timegm((2026, 12, 21, 10, 0, 0, 0, 0, 0)))
            return [(state, d[:14]) for _, state, d in got]
        for job, desc, lost in (("lanes/smk-g1-aaaaaaaa.cmd", "queued on aftermath in group g1: #11 #13", "not checked, q"),
                                ("smokeg1-aaaaaaaa-w.cmd", "g1, 2 members: 9 tests green in 1m00s; real window queued", "not checked, q"),
                                (sp.window_name(11, A) + ".cmd", "9 tests green in 1m00s; real window queued", "smoke job lost"),
                                ("lanes/" + sp.job_name(11, A) + ".cmd", "queued on aftermath", "smoke job lost")):
            with self.subTest(job):
                f = q / job
                f.write_text("")
                os.utime(f, (0, 0))   # its place in the queue: older than any limit
                held = f.rename(q / (job + ".held"))
                self.assertEqual((poll(desc, 0), poll(desc, 5.9)), ([], []))
                self.assertFalse(any(f.stem in n for n in sp.ours(q)[1]))   # no slot, and its PR is not busy
                self.assertEqual(poll(desc, 6.1), [("error", lost)])
                self.assertIn("held by hand for 6.1 h (limit 6)", " ".join(said))
                held.unlink()

    def test_a_held_job_let_go_during_the_poll_is_not_lost(self):
        sp.limits.get = lambda key: 10 ** 9
        got, q = self.posted(), self.tmp / "q"
        (q / "done").mkdir()
        job = sp.job_name(11, A)
        (q / "done" / (job + ".log")).write_text("x\n")
        self.statuses[A] = [{"context": sp.CONTEXT, "state": "pending", "description": "queued on aftermath", "updated_at": "2026-12-21T08:00:00Z"}]
        now = sp.calendar.timegm((2026, 12, 21, 10, 0, 0, 0, 0, 0))
        prs = [{"number": 11, "sha": A}]
        look = lambda: sp.sweep(prs, {A: self.statuses[A][0]}, q, set(), {}, False, False, now, self.gh)   # the snapshot saw no job
        for place, pid, lost in (("lanes", None, False), ("lanes/running", os.getpid(), False), ("lanes/running", 2 ** 22 + 1, True)):
            with self.subTest(place=place, pid=pid):
                got.clear()
                f = q / place / (job + ".cmd")
                f.write_text("")
                if pid:
                    f.with_suffix(".pid").write_text("1 %d" % pid)
                look()
                self.assertEqual([s for _, s, _ in got], ["error"] if lost else [])
                f.unlink()

    def test_a_job_that_finishes_during_the_poll_keeps_its_result(self):
        sp.limits.get = lambda key: 10 ** 9
        got = self.posted()
        q = self.tmp / "q"
        (q / "done").mkdir()
        (q / "done" / (sp.job_name(11, A) + ".log")).write_text("x\n")
        live = q / "lanes" / "running" / (sp.job_name(11, A) + ".cmd")
        pending = {"context": sp.CONTEXT, "state": "pending", "updated_at": "2026-12-21T08:00:00Z"}
        now = sp.calendar.timegm((2026, 12, 21, 10, 0, 0, 0, 0, 0))
        states = []

        def gh(path):   # each status read returns the next state; the job ends at the first read
            if "/status?" in path:
                live.unlink(missing_ok=True)
                return {"statuses": [dict(pending, state=states.pop(0))]}
            return self.gh(path)
        # live when the poll starts, done by the time its status is read (its success post still on the way)
        live.write_text("")
        states[:] = ["pending", "pending"]
        sp.poll(post=False, dry=False, gh=gh, develop=C, now=now)
        self.assertEqual(got, [])
        # not live at the snapshot, and its success lands between the status read and the post
        states[:] = ["pending", "success"]
        sp.poll(post=False, dry=False, gh=gh, develop=C, now=now)
        self.assertEqual(got, [])

    def test_a_pending_on_a_pr_turned_draft_is_swept_too(self):
        sp.limits.get = lambda key: 10 ** 9
        got = self.posted()
        q = self.tmp / "q"
        (q / "done").mkdir()
        (q / "done" / (sp.job_name(11, A) + ".log")).write_text("EXIT 137 2026-12-21 08:30:00\n")
        self.statuses[A] = [{"context": sp.CONTEXT, "state": "pending", "updated_at": "2026-12-21T08:00:00Z"}]
        real = self.gh
        self.gh = lambda path: [dict(p, draft=True) for p in real(path)] if "/pulls?" in path else real(path)
        sp.poll(post=False, dry=False, gh=self.gh, develop=C, now=sp.calendar.timegm((2026, 12, 21, 10, 0, 0, 0, 0, 0)))
        self.assertEqual([(sha, state) for sha, state, _ in got], [(A, "error")])

    def test_an_old_job_a_lane_started_first_is_not_replaced(self):
        sp.limits.get = lambda key: 0
        got = self.posted()
        gone = self.tmp / "q" / "lanes" / (sp.job_name(11, C) + ".cmd")   # listed, then moved to running/ by a lane
        real = sp.ours
        sp.ours = lambda q: ({11: [gone]}, set())
        try:
            sp.poll(post=False, dry=False, gh=self.gh, develop=C)
        finally:
            sp.ours = real
        self.assertEqual([f for f in (self.tmp / "q" / "lanes").iterdir() if f.is_file()], [])
        self.assertEqual(got, [])

    def test_a_dropped_job_is_renamed_away_and_its_head_gets_error(self):
        sp.limits.get = lambda key: 0
        got = self.posted()
        old = self.tmp / "q" / "lanes" / (sp.job_name(11, C) + ".cmd")
        old.write_text("x --sha %s\n" % C)
        sp.poll(post=False, dry=False, gh=self.gh, develop=C)
        self.assertEqual(sorted(f.name for f in (self.tmp / "q" / "lanes").iterdir() if f.is_file()),
                         [sp.job_name(11, A) + ".cmd"])
        self.assertEqual([(sha, state) for sha, state, _ in got], [(C, "error"), (A, "pending")])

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


class Superseded(unittest.TestCase):
    def test_a_head_that_moved_before_the_lane_started_gets_error(self):
        with tempfile.TemporaryDirectory() as t:
            t = Path(t)
            g = lambda d, *a: subprocess.run(["git", "-C", str(d), *a], capture_output=True, text=True, check=True).stdout.strip()
            src, wt = t / "src", t / "wt"
            src.mkdir()
            g(src, "init", "-q")
            g(src, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "a")
            g(src, "branch", "-f", "develop")
            g(src, "update-ref", "refs/pull/5/head", "HEAD")
            subprocess.run(["git", "clone", "-q", str(src), str(wt)], check=True)
            got, real = [], smoke.post
            smoke.post = lambda sha, state, desc, enabled: got.append((sha, state, desc))
            try:
                a = argparse.Namespace(cmd="lane", pr=5, sha=A, wt=str(wt), out=str(t / "out"), target=None, post=False,
                                       remove_after=[])
                self.assertEqual(smoke.guarded(smoke.lane, a), 2)
            finally:
                smoke.post = real
            self.assertEqual([(sha, state) for sha, state, _ in got], [(A, "error")])
            self.assertIn("superseded by %s" % g(src, "rev-parse", "--short=8", "HEAD"), got[0][2])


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
