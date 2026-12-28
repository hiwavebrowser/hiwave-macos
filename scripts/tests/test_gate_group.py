#!/usr/bin/env python3
"""The group check (scripts/gate/group.py): who is in, one check for all, what each head hears, and how a red group finds its
member. A real little repository; cargo and GitHub are stand-ins. Run: python3 scripts/tests/test_gate_group.py"""
import json
import os
import re
import subprocess
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock

GATE = Path(__file__).resolve().parents[1] / "gate"
sys.path.insert(0, str(GATE))
import group  # noqa: E402
import smoke  # noqa: E402


def review(writes, line, head="", login="someone", state="COMMENTED"):
    return {"author": {"login": login}, "writes": writes, "state": state, "body": (line % head if "%s" in line else line) + "\n\nmore"}


def on_github(head, labels=("r1-clear",), checks=None, r2=(True, "R2 PASS @ %s"), **kv):
    checks = {**{n: "SUCCESS" for n in group.NEED}, **(checks or {})}
    nodes = [{"context": n, "state": v} if n.startswith("hosted ") else {"name": n, "conclusion": v} for n, v in checks.items() if v != "no"]
    return {"state": "OPEN", "isDraft": False, "baseRefName": "develop", "isCrossRepository": False, "headRefOid": head, "labels": {"nodes": [{"name": l} for l in labels]},
            "reviews": {"nodes": [review(*r2, head)] if r2 else []},
            "commits": {"nodes": [{"commit": {"statusCheckRollup": {"contexts": {"pageInfo": {"hasNextPage": False}, "nodes": nodes}}}}]}, **kv}


class Finished(unittest.TestCase):
    def test_only_a_pr_with_its_reviews_and_ci_done_may_be_in(self):
        ok = lambda kind="full", taken=(), **kv: group.unfinished(on_github("a", **kv), kind, taken)
        self.assertEqual(ok(), "")
        self.assertEqual(ok(checks={"draft: checks not run": "FAILURE", "extra": "SKIPPED", "aftermath-smoke": "PENDING"}), "")
        self.assertEqual(ok("test", labels=()), "")
        self.assertEqual(ok(labels=("r1-clear", "r2-fail")), "")   # the stamp bot's label decides nothing
        self.assertIn("reviews not finished (no r1-clear)", ok(labels=()))
        for v in ("FAILURE", None, "CANCELLED", "no"):
            self.assertIn("CI not green: f1-test-compile", ok(checks={"f1-test-compile": v}))
        self.assertIn("CI not green: other", ok(checks={"other": "FAILURE"}))
        red = {"hosted rustkit-engine": "FAILURE", "hosted rustkit-css": "SUCCESS"}
        self.assertIn("red on a hosted machine: rustkit-engine (--hosted-red-ok", ok(checks=red))
        self.assertEqual(ok(checks=red, taken=["rustkit-engine"]), "")
        self.assertIn("red on a hosted machine: rustkit-js (", ok(checks={**red, "hosted rustkit-js": "FAILURE"}, taken=["rustkit-engine"]))
        self.assertIn("CI not green: other", ok(checks={**red, "other": "FAILURE"}, taken=["rustkit-engine"]))
        self.assertIn("no-check", ok(labels=("r1-clear", "no-check")))
        self.assertIn("green check already", ok(checks={"aftermath-smoke": "SUCCESS"}))
        for kv in ({"isDraft": True}, {"state": "MERGED"}, {"baseRefName": "master"}, {"isCrossRepository": True}):
            self.assertIn("not an open", ok(**kv))

    def test_only_the_newest_pr_suites_run_counts(self):
        def look(*runs, taken=()):
            """runs: (name, conclusion or None while it runs, minute it started)"""
            p = on_github("a")
            p["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["contexts"]["nodes"] += [
                {"name": n, "conclusion": c, "status": "COMPLETED" if c else "IN_PROGRESS", "startedAt": "2026-12-24T17:%02d:00Z" % at if at else None,
                 "checkSuite": {"workflowRun": {"workflow": {"name": "PR suites"}}}} for n, c, at in runs]
            return group.unfinished(p, "full", taken)
        red, job = ("pr-suites", "FAILURE", 10), "suites / linux-1 rustkit-engine"
        nobody_asked = [("choose suites", "SKIPPED", 30), ("no suites asked", "SKIPPED", 30)]
        self.assertEqual(look(*nobody_asked), "")
        self.assertEqual(look(red, (job, "FAILURE", 5), (job, "SUCCESS", 15), ("pr-suites", "SUCCESS", 20), *nobody_asked), "")
        self.assertEqual(look(("pr-suites", "SUCCESS", 20), red), "")   # in whatever order GitHub lists them
        for runs in ((red, *nobody_asked), (red, ("pr-suites", "SUCCESS", 5))):
            self.assertIn("red on a hosted machine: pr-suites (--hosted-red-ok", look(*runs))
            self.assertEqual(look(*runs, taken=["pr-suites"]), "")   # with a reason, as a hosted suite
        self.assertEqual(look(red, (job, None, 15), taken=["pr-suites"]), "CI not green: pr-suites (PENDING)")
        self.assertEqual(look(("pr-suites", "SUCCESS", 10), (job, None, 15)), "CI not green: pr-suites (PENDING)")
        self.assertEqual(look(("pr-suites", "SUCCESS", 10), (job, None, None)), "CI not green: pr-suites (PENDING)")
        self.assertEqual(look(("pr-suites", "SUCCESS", 10), (job, "SUCCESS", 15)), "CI not green: pr-suites (PENDING)")   # between two jobs
        self.assertEqual(look(("pr-suites", "SUCCESS", 10), (job, "CANCELLED", 15)), "CI not green: pr-suites (CANCELLED)")

    def test_the_r2_that_counts_is_ours_and_names_this_head(self):
        head = "82cd7f8715b7879024043b0c701d401c090a998b"
        look = lambda *said: group.unfinished({**on_github(head), "reviews": {"nodes": list(said)}}, "full")
        ours, passed = True, review(True, "R2 PASS @ " + head)
        self.assertEqual(look(passed), "")
        self.assertEqual(look(review(ours, "R2 PASS @ 82cd7f871")), "")
        self.assertEqual(look(review(ours, "R2 FAIL @ 0123456789"), passed), "")   # an older head's
        for said in ((), (review(ours, "R2 PASS @ 0123456789"),), (review(ours, "R1 CLEAR @ " + head),), (review(ours, "See below\nR2 PASS @ " + head),),
                     (review(False, "R2 PASS @ " + head),), (review(ours, "R2 PASS @ " + head, state="DISMISSED"),), (review(ours, "R2 PASS @ " + head, login="cursor[bot]"),),
                     (review(ours, "R2-STAMP: PASS @ " + head),)):
            self.assertIn("no R2 PASS at this head", look(*said), said)
        for said in ((passed, review(ours, "R2 FAIL @ " + head)), (review(ours, "R2 FAIL @ " + head), passed)):
            self.assertIn("R2 FAIL at this head", look(*said))
        self.assertIn("no R2 PASS", look({"author": None, "writes": False, "state": "COMMENTED", "body": "R2 PASS @ " + head}))
        self.assertIn("reviews(last:100)", group.FIELDS)

    def test_who_can_write_is_asked_once_per_reviewer_and_no_answer_stops_the_cut(self):
        nodes = [{"author": {"login": l}, "state": "COMMENTED", "body": b} for l, b in (
            ("ann", "R2 PASS @ a"), ("ann", "R2 PASS @ b"), ("bob", "R2 PASS @ a"), ("cat", "nice"), ("ghost", "R2 PASS @ a"))] + [{"author": None, "state": "COMMENTED", "body": None}]
        asked = []

        def gh(cmd, **kw):
            done = lambda rc, out="", err="": types.SimpleNamespace(returncode=rc, stdout=out, stderr=err)
            if "graphql" in cmd:
                return done(0, json.dumps({"data": {"repository": {"p1": {"reviews": {"nodes": [dict(n) for n in nodes]}}}}}))
            asked.append(cmd[2].split("/")[-2])
            return {"ann": done(0, "write\n"), "bob": done(0, "read\n"), "ghost": self.ghost}[asked[-1]]
        self.ghost = types.SimpleNamespace(returncode=1, stdout="", stderr="gh: Not Found (HTTP 404)")
        with mock.patch.object(group.subprocess, "run", gh):
            self.assertEqual([r["writes"] for r in group.ask([1])[1]["reviews"]["nodes"]], [True, True, False, False, False, False])
            self.assertEqual(asked, ["ann", "bob", "ghost"])
            self.ghost.stderr = "HTTP 502"
            self.assertRaises(RuntimeError, group.ask, [1])


class Search(unittest.TestCase):
    def look(self, fails):
        self.asked = []
        return group.search([1, 2, 3, 4, 5, 6], lambda prs: self.asked.append(list(prs)) or fails(set(prs)))

    def test_it_names_the_member_or_members_that_fail_by_themselves(self):
        self.assertEqual(self.look(lambda s: "fail" if 5 in s else "ok"), ([5], ""))
        self.assertLessEqual(len({tuple(a) for a in self.asked}), 8)   # each set of members is built once (find keeps the answers)
        self.assertEqual(sorted(self.look(lambda s: "fail" if s & {2, 6} else "ok")[0]), [2, 6])
        self.assertEqual(sorted(self.look(lambda s: "fail" if s else "ok")[0]), [1, 2, 3, 4, 5, 6])
        self.assertEqual(group.search([7], lambda prs: "fail" if prs else "ok"), ([7], ""))   # a group of one

    def test_it_names_nobody_when_no_single_member_explains_it(self):
        for fails, why in ((lambda s: "ok", "passes on the second run"), (lambda s: "fail", "fails on develop too"),
                           (lambda s: "fail" if {1, 5} <= s else "ok", "no single member"), (lambda s: "fail" if len(s) == 6 else "no build" if s else "ok", "no single member"),
                           (lambda s: "fail" if 3 in s else "no build" if s and 3 not in s and len(s) == 5 else "ok", "does not build without #3")):
            bad, said = self.look(fails)
            self.assertEqual(bad, [])
            self.assertIn(why, said)


class Bed(unittest.TestCase):
    """PR n adds the file n.rs; the suite's test m::t<n> fails in a tree that has a file named in self.broken."""
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="group_")).resolve()
        self.addCleanup(__import__("shutil").rmtree, self.tmp, ignore_errors=True)
        self.src, self.wt, self.out = self.tmp / "src", self.tmp / "wt", self.tmp / "smokeg7-0123abcd"
        self.lanes = self.tmp / "q/lanes"
        (self.lanes / "running").mkdir(parents=True)
        self.g(self.tmp, "init", "-q", "-b", "develop", self.src)
        self.commit("lib.rs", "x")
        self.heads = {n: self.pr(n, "%d.rs" % n) for n in range(1, 7)}
        self.g(self.tmp, "clone", "-q", self.src, self.wt)
        self.posts, self.ran, self.windows, self.log = [], [], [], None
        self.broken = {}   # test -> the files that together break it
        self.github = {n: on_github(h) for n, h in self.heads.items()}
        plan = {k: [] for k in ("stages", "tip_gate", "touched", "edited")}
        plan.update(workspace=False, smoke=["suites", "startup"], suites=[{"crate": "one", "args": "test -p one --lib", "window_args": None}])
        md = {"packages": [{"name": "one", "targets": [{"name": "one", "kind": ["lib"]}], "dependencies": []}]}
        app = self.tmp / "target/debug/hiwave"
        app.parent.mkdir(parents=True)
        app.write_text("")
        for p in (mock.patch.object(smoke, "metadata", lambda *a: md), mock.patch.object(smoke.paths, "plan", lambda *a, **k: plan),
                  mock.patch.object(smoke, "disk_low", lambda p: ""), mock.patch.object(smoke, "run", self.run_),
                  mock.patch.object(smoke, "queue_window", lambda a, out: self.windows.append(1) or 0),
                  mock.patch.object(group.smoke_poll, "post_status", lambda sha, state, desc, on: self.posts.append((sha, state, desc[:140]))),
                  mock.patch.object(group.smoke_poll, "clone_source", lambda: "/clone"),
                  mock.patch.object(group, "ask", lambda prs: {n: self.github[n] for n in prs}), mock.patch("builtins.print"),
                  mock.patch.dict(os.environ, {"GATE_QUEUE_DIR": str(self.tmp / "q"), "GATE_STATE_DIR": str(self.tmp / "state")})):
            p.start()
            self.addCleanup(p.stop)
        self.addCleanup(smoke.GROUP.clear)

    def g(self, cwd, *args):
        return subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.com", *map(str, args)], cwd=cwd, check=True,
                              capture_output=True, text=True).stdout.strip()

    def commit(self, name, text):
        (self.src / name).write_text(text)
        self.g(self.src, "add", name)
        self.g(self.src, "commit", "-q", "-m", name)
        return self.g(self.src, "rev-parse", "HEAD")

    def pr(self, n, name, text="x"):
        self.g(self.src, "checkout", "-q", "--detach", "develop")
        head = self.commit(name, text)
        self.g(self.src, "update-ref", "refs/pull/%d/head" % n, head)
        self.g(self.src, "checkout", "-q", "develop")
        return head

    def run_(self, cmd, log, cwd, env, timeout_s):
        self.ran.append(" ".join(cmd[3:]))
        here = {p.name for p in self.wt.glob("*.rs")}
        asked = cmd[cmd.index("--exact") + 1:] if "--exact" in cmd else ["m::a", "m::b"]
        bad = [] if "-p one" not in self.ran[-1] or "--no-run" in cmd else [t for t in asked if self.broken.get(t) is not None and self.broken[t] <= here]
        text = "test result: %s. %d passed; %d failed; 0 ignored\n" % ("FAILED" if bad else "ok", len(asked) - len(bad), len(bad))
        if bad:
            text = "failures:\n%s\n%s\nerror: 1 target failed:\n" % ("".join("    %s\n" % b for b in bad), text)
        log.write_text(self.log or text)
        return (101 if bad or self.log else 0), 1.0

    def own_check(self, n, at=1000):
        f = self.lanes / ("smk-pr%d-%s.cmd" % (n, self.heads[n][:8]))
        f.write_text("own %d" % n)
        os.utime(f, (at + n, at + n))
        return f

    def spec(self, members, name="g7"):
        f = self.tmp / "state/groups" / (name + ".json")
        group.write(f, {"name": name, "members": [{"pr": n, "head": self.heads[n], "kind": "full"} for n in members]})
        for n in members:
            self.own_check(n).rename(self.lanes / ("smk-pr%d-%s.cmd.grouped" % (n, self.heads[n][:8])))
        return f

    def args(self, cmd="lane", **kv):
        return types.SimpleNamespace(**{**dict(cmd=cmd, wt=str(self.wt), out=str(self.out), pr=None, sha=None, group=None, post=True, target=self.tmp / "target",
                                               lane_only=False, remove_after=None), **kv})

    def lane(self, members):
        return smoke.guarded(smoke.lane, self.args(group=str(self.spec(members))))

    def last(self):
        """{pr: (state, text)}: what each head shows now"""
        by = {h: n for n, h in self.heads.items()}
        return {by[sha]: (state, desc) for sha, state, desc in self.posts}

    def queued(self):
        return sorted(f.name for f in self.lanes.glob("*.cmd"))

    def all_back(self, members, *words):
        self.assertEqual(self.queued(), sorted("smk-pr%d-%s.cmd" % (n, self.heads[n][:8]) for n in members))
        for n in members:
            state, text = self.last()[n]
            self.assertEqual(state, "pending")
            for w in ("own check queued again", *words):
                self.assertIn(w, text)
            self.assertEqual(os.stat(self.lanes / ("smk-pr%d-%s.cmd" % (n, self.heads[n][:8]))).st_mtime, 1000 + n)
        self.assertEqual(list((self.tmp / "state/groups/green").glob("*")), [])


class Green(Bed):
    def test_every_head_is_green_and_names_the_group_and_the_file_has_what_the_merge_needs(self):
        six = list(self.heads)
        self.assertEqual(self.lane(six), 0)
        self.assertEqual({s for s, _ in self.last().values()}, {"pending"})
        self.assertFalse((self.tmp / "state/groups/green/g7.json").exists())   # the window phase is still to come
        st = json.loads((self.out / "smoke.json").read_text())
        smoke.GROUP.clear()   # the window phase is a process of its own
        smoke.GROUP.update(st["group"])
        smoke.post(st["sha"], "success", "8123 tests + startup + RW smoke green in 48m12s", True)
        d = json.loads((self.tmp / "state/groups/green/g7.json").read_text())
        for n, (state, text) in self.last().items():
            self.assertEqual(state, "success")
            for w in ["g7 tree %s" % d["tree"][:8], "8123 tests"] + ["%d@%s" % (k, self.heads[k][:7]) for k in six]:
                self.assertIn(w, text)
        self.assertEqual([(m["pr"], m["head"]) for m in d["members"]], list(self.heads.items()))
        self.assertEqual(d["base"], self.g(self.src, "rev-parse", "develop"))
        self.assertEqual(d["files"], ["%d.rs" % n for n in six])
        for n in six:   # merged one by one, as the merge tool will: develop gets the tree that was tested
            self.g(self.src, "merge", "-q", "--no-ff", "-m", "m", self.heads[n])
        self.assertEqual(self.g(self.src, "rev-parse", "develop^{tree}"), d["tree"])

    def test_a_group_may_ask_for_the_whole_window_set(self):
        for ask in (False, True):
            f = self.spec([1, 2])
            group.write(f, {**json.loads(f.read_text()), "window": ask})
            self.assertEqual(smoke.guarded(smoke.lane, self.args(group=str(f))), 0)
            st = json.loads((self.out / "smoke.json").read_text())
            self.assertEqual(st["window"], [smoke.STARTUP_CHECK] + (smoke.rw_smoke_checks() if ask else []))
        self.assertGreater(len(st["window"]), 5)

    def test_a_head_that_moves_during_the_check_leaves_no_green_group(self):
        self.lane([1, 2])
        self.pr(2, "2.rs", "newer")
        st = json.loads((self.out / "smoke.json").read_text())
        smoke.post(st["sha"], "success", "9 tests", True)
        self.all_back([1, 2], "#2 moved while the group ran")

    def test_the_parked_checks_go_once_every_head_is_green(self):
        self.lane([1, 2])
        smoke.post(smoke.GROUP["commit"], "success", "9 tests", True)
        self.assertEqual(sorted(f.suffix for f in self.lanes.glob("smk-pr*")), [".superseded"] * 2)

    def test_a_status_github_does_not_take_leaves_no_green_group(self):
        self.lane([1, 2])
        real = lambda sha, state, desc, on: self.posts.append((sha, state, desc[:140])) or not (state == "success" and sha == self.heads[2])
        with mock.patch.object(group.smoke_poll, "post_status", real), mock.patch.object(group, "AGAIN_S", 0):
            self.assertEqual(smoke.guarded(lambda a: setattr(a, "posted_sha", smoke.GROUP["commit"]) or smoke.post(smoke.GROUP["commit"], "success", "9 tests", True),
                                           self.args("window")), 2)
        self.assertEqual(sum(s == "success" and sha == self.heads[2] for sha, s, _ in self.posts), 3)
        self.all_back([1, 2], "did not take the status for #2")

    def test_a_trial_without_statuses_writes_no_green_file(self):
        self.lane([1, 2])
        smoke.post(smoke.GROUP["commit"], "success", "9 tests", False)
        self.assertTrue((self.tmp / "state/groups/trial/g7.json").exists())
        self.all_back([1, 2], "g7 was a trial")


class Start(Bed):
    def test_a_moved_head_a_conflict_and_a_lost_review_are_out_before_the_start(self):
        self.spec([1, 2, 3, 4])
        self.pr(2, "2.rs", "newer")
        self.github[2] = on_github(self.g(self.src, "rev-parse", "refs/pull/2/head"))
        self.github[3] = on_github(self.heads[3], r2=(True, "R2 FAIL @ %s"))
        self.commit("4.rs", "develop has it now")
        self.assertEqual(self.lane([1, 2, 3, 4]), 0)
        self.assertEqual([m["pr"] for m in smoke.GROUP["members"]], [1])
        for n, w in ((2, "head moved to"), (3, "reviews not finished"), (4, "conflicts with develop")):
            self.assertIn("own check queued again; left g7: " , self.last()[n][1])
            self.assertIn(w, self.last()[n][1])
        self.assertEqual(len(self.queued()), 3)
        self.assertEqual({p.name for p in self.wt.glob("*.rs")}, {"lib.rs", "1.rs", "4.rs"})

    def test_without_an_answer_from_github_every_member_gets_its_own_check_back(self):
        with mock.patch.object(group, "ask", side_effect=RuntimeError("GitHub did not answer")):
            self.assertEqual(self.lane([1, 2]), 2)
        self.all_back([1, 2], "GitHub did not answer")
        self.assertEqual(self.ran, [])


    def test_a_fetch_that_fails_at_the_very_start_gives_them_back_too(self):
        self.g(self.wt, "remote", "set-url", "origin", self.tmp / "gone")
        self.assertEqual(self.lane([1, 2]), 2)
        self.all_back([1, 2])
        self.assertEqual(self.ran, [])


    def test_a_github_that_hangs_keeps_nobodys_check_parked(self):
        self.g(self.wt, "remote", "set-url", "origin", self.tmp / "gone")
        with mock.patch.object(group.smoke_poll, "post_status", side_effect=subprocess.TimeoutExpired("gh", 60)):
            self.assertEqual(self.lane([1, 2, 3]), 2)
        self.assertEqual(len(self.queued()), 3)
        smoke.GROUP["commit"] = "x"
        smoke.post("x", "failure", "said again", True)   # a second round does not call a queued check missing
        self.all_back([1, 2, 3], "said again")


class OnTop(Bed):
    """g8 (PRs 4 and 5) stands on g7 (PRs 1 and 2)."""
    def check(self, name, members, on=None, job=True):
        """The lane phase of a group; `job`: its job is in running/ from then on."""
        f = self.spec(members, name)
        group.write(f, {**json.loads(f.read_text()), **({"on": on} if on else {})})
        if job:
            (self.lanes / "running" / ("smk-%s-0123abcd.cmd" % name)).write_text("")
        rc = smoke.guarded(smoke.lane, self.args(group=str(f), out=str(self.tmp / ("smoke%s-0123abcd" % name))))
        return rc, dict(smoke.GROUP)

    def ends(self, spec, state="success"):
        smoke.GROUP.clear()
        smoke.GROUP.update(spec)
        smoke.post(spec["commit"], state, "9 tests" if state == "success" else "real window FAIL x", True)
        (self.lanes / "running" / ("smk-%s-0123abcd.cmd" % spec["name"])).unlink()

    def green(self, name):
        f = self.tmp / "state/groups/green" / (name + ".json")
        return json.loads(f.read_text()) if f.exists() else None

    def merge(self, *prs):
        for n in prs:
            self.g(self.src, "merge", "-q", "--no-ff", "-m", "m", self.heads[n])
            self.github[n] = on_github(self.heads[n], state="MERGED")

    def test_it_is_tested_on_develop_plus_the_earlier_group_and_its_file_says_so(self):
        for first in ("running", "green"):
            with self.subTest(first):
                self.setUp()
                _, seven = self.check("g7", [1, 2])
                if first == "green":
                    self.ends(seven)
                rc, eight = self.check("g8", [4, 5], on="g7")
                self.assertEqual((rc, eight["name"]), (0, "g8"))
                self.assertEqual({p.name for p in self.wt.glob("*.rs")}, {"lib.rs", "1.rs", "2.rs", "4.rs", "5.rs"})
                self.assertEqual(json.loads((self.tmp / "smokeg8-0123abcd/smoke.json").read_text())["base"], eight["under"])   # the plan is for its own changes
                self.ends(eight)
                d = self.green("g8")
                self.assertEqual(d["base"], self.g(self.src, "rev-parse", "develop"))
                self.assertEqual(d["on"], {"name": "g7", "tree": seven["tree"], "members": [{"pr": n, "head": self.heads[n]} for n in (1, 2)]})
                self.assertEqual((d["files"], [m["pr"] for m in d["members"]]), (["4.rs", "5.rs"], [4, 5]))
                ran = {r["step"][5:]: r["tests"] for r in json.loads((self.tmp / "smokeg8-0123abcd/smoke.json").read_text())["results"] if r["step"].startswith("test-") and r["tests"]}
                self.assertEqual((d["suites"], "suites_from" in d), (ran, False))   # what ran here, nothing of g7's
                self.assertRegex(self.last()[4][1], r"^g8 tree %s 4@\w+ 5@\w+; on g7; 9 tests" % d["tree"][:8])
                self.merge(1, 2)
                self.assertEqual(self.g(self.src, "rev-parse", "develop^{tree}"), d["on"]["tree"])
                self.merge(4, 5)
                self.assertEqual(self.g(self.src, "rev-parse", "develop^{tree}"), d["tree"])

    def test_once_the_earlier_group_is_merged_it_is_an_ordinary_group(self):
        self.ends(self.check("g7", [1, 2])[1])
        self.merge(1, 2)
        self.ends(self.check("g8", [4, 5], on="g7")[1])
        self.assertNotIn("on", self.green("g8"))
        self.assertEqual(self.green("g8")["base"], self.g(self.src, "rev-parse", "develop"))
        self.assertNotIn("on g7", self.last()[4][1])

    def test_half_merged_only_the_rest_goes_on_top_and_all_are_named(self):
        self.ends(self.check("g7", [1, 2])[1])
        self.merge(1)
        self.ends(self.check("g8", [4, 5], on="g7")[1])
        self.assertEqual([m["pr"] for m in self.green("g8")["on"]["members"]], [1, 2])
        self.merge(2, 4, 5)
        self.assertEqual(self.g(self.src, "rev-parse", "develop^{tree}"), self.green("g8")["tree"])

    def test_it_does_not_start_on_a_group_that_is_red_gone_moved_or_not_started(self):
        for what, why in (("red", "is not green"), ("gone", "has no job any more"), ("moved", "#2 of g7, which it stands on, moved"), ("closed", "#2 of g7, which it stands on, moved or was closed"), ("waiting", "has not started")):
            with self.subTest(what):
                self.setUp()
                if what == "waiting":
                    self.spec([1, 2])
                    (self.lanes / "smk-g7-0123abcd.cmd").write_text("")
                else:
                    seven = self.check("g7", [1, 2])[1]
                    if what == "red":
                        self.ends(seven, "failure")
                    elif what == "gone":
                        (self.lanes / "running/smk-g7-0123abcd.cmd").unlink()
                    else:
                        self.github[2] = on_github("f" * 40) if what == "moved" else on_github(self.heads[2], state="CLOSED")
                self.ran.clear()
                self.assertEqual(self.check("g8", [4, 5], on="g7")[0], 2)
                self.assertEqual(self.ran, [])
                for n in (4, 5):
                    self.assertTrue(self.own(n).exists())
                    self.assertIn("own check queued again", self.last()[n][1])
                self.assertIn(why, " ".join(t for _, _, t in self.posts) + self.said())

    def own(self, n):
        return self.lanes / ("smk-pr%d-%s.cmd" % (n, self.heads[n][:8]))

    def said(self):
        return json.dumps([json.loads(f.read_text()) for f in (self.tmp / "state/groups").glob("*.json")])

    def test_when_the_earlier_group_ends_red_it_is_void_green_or_not(self):
        for first in ("the later one is green", "the later one still runs"):
            with self.subTest(first):
                self.setUp()
                seven, eight = self.check("g7", [1, 2])[1], self.check("g8", [4, 5], on="g7")[1]
                nine = self.check("g9", [6], on="g8")[1]
                self.assertEqual([m["pr"] for m in nine["on"]["members"]], [1, 2, 4, 5])
                if "green" in first:
                    self.ends(eight)
                    self.ends(nine)
                    self.assertTrue(self.green("g8") and self.green("g9"))
                self.ends(seven, "failure")
                if "runs" in first:
                    self.ends(eight)
                    self.ends(nine)
                self.assertEqual((self.green("g8"), self.green("g9")), (None, None))
                for n in (1, 2, 4, 5, 6):   # nobody is left green, and everybody's own check is back
                    self.assertEqual(self.last()[n][0], "pending", n)
                    self.assertTrue(self.own(n).exists(), n)
                self.assertIn("g7", self.last()[4][1])

    def test_the_earlier_group_may_turn_red_at_any_moment_while_the_later_one_says_green(self):
        """Two processes: g7 goes red just before the n-th thing g8's end does. No order leaves g8 green."""
        real_tell, real_write, real_drop = group.tell, group.write, group.drop_parked
        for when in ("before the file", "after the file", "first status", "last status", "after the parked checks"):
            with self.subTest(when):
                self.setUp()
                seven, eight = self.check("g7", [1, 2])[1], self.check("g8", [4, 5], on="g7")[1]
                left = [when]

                def now(at):
                    if left == [at]:
                        left.clear()
                        group.ended("g7", "is not green", True)

                def write(path, d):
                    if path.parent.name == "green":
                        now("before the file")
                    real_write(path, d)
                    if path.parent.name == "green":
                        now("after the file")

                def tell(m, state, desc, on):
                    if state == "success":
                        now("first status" if m["pr"] == 4 else "last status")
                    return real_tell(m, state, desc, on)

                def drop(m):
                    real_drop(m)
                    if m["pr"] == 5:
                        now("after the parked checks")
                with mock.patch.object(group, "write", write), mock.patch.object(group, "tell", tell), mock.patch.object(group, "drop_parked", drop):
                    self.ends(eight)
                self.assertEqual(left, [])
                self.assertIsNone(self.green("g8"))
                for n in (4, 5):
                    self.assertEqual(self.last()[n][0], "pending")
                    self.assertTrue(self.own(n).exists())

    def test_both_ends_may_make_it_void_at_the_same_moment(self):
        """The other job does the whole clean-up just before this one reads the green file, or moves a parked check back."""
        read, rename = Path.read_text, Path.rename
        for spot in ("read", "rename"):
            with self.subTest(spot):
                self.setUp()
                seven, eight = self.check("g7", [1, 2])[1], self.check("g8", [4, 5], on="g7")[1]
                self.ends(eight)
                green, other = self.tmp / "state/groups/green/g8.json", []

                def first(at, path):
                    if at == spot and not other and (path == green if at == "read" else path.suffix == ".superseded"):
                        other.append(1)
                        group.void(green, eight, True)

                def read_(path, *a, **k):
                    first("read", path)
                    return read(path, *a, **k)

                def rename_(path, to):
                    first("rename", path)
                    return rename(path, to)
                with mock.patch.object(Path, "read_text", read_), mock.patch.object(Path, "rename", rename_):
                    self.ends(seven, "failure")
                self.assertEqual(other, [1])
                self.assertIsNone(self.green("g8"))
                for n in (1, 2, 4, 5):
                    self.assertEqual(self.last()[n][0], "pending")
                    self.assertTrue(self.own(n).exists())
        with mock.patch.object(Path, "rename", lambda path, to: None):   # two processes, two temporary files
            for pid in (11, 12):
                with mock.patch.object(os, "getpid", lambda: pid):
                    group.write(self.tmp / "state/groups/g7.json", {})
        self.assertEqual(len(list((self.tmp / "state/groups").glob("g7.json.*.tmp"))), 2)

    def test_giving_a_group_back_makes_the_one_on_top_void(self):
        self.check("g7", [1, 2])
        eight = self.check("g8", [4, 5], on="g7")[1]
        (self.lanes / "running/smk-g7-0123abcd.cmd").unlink()
        with mock.patch.object(group.smoke_poll, "status_of", lambda sha: None):
            self.assertEqual(group.give_back(types.SimpleNamespace(name="g7", post=True)), 0)
        self.ends(eight)
        self.assertIsNone(self.green("g8"))
        self.assertIn("void: g7, which it stands on, is gone", self.last()[4][1])

    def test_a_red_one_looks_for_its_member_on_top_of_the_earlier_group(self):
        self.ends(self.check("g7", [1, 2])[1])
        self.broken = {"m::b": {"1.rs", "4.rs"}}   # PR 4 fails only together with g7's PR 1
        self.assertEqual(self.check("g8", [3, 4, 5], on="g7")[0], 1)
        smoke.GROUP.clear()
        self.assertEqual(smoke.guarded(group.find, self.args("find", out=str(self.tmp / "smokeg8-0123abcd"))), 1)
        self.assertEqual(self.last()[4][0], "failure")
        self.assertIn("fails on develop + g7 with this PR alone", self.last()[4][1])
        rest = json.loads((self.tmp / "state/groups/g8b.json").read_text())
        self.assertEqual(([m["pr"] for m in rest["members"]], rest["on"]), ([3, 5], "g7"))
        self.assertIn("ended", json.loads((self.tmp / "state/groups/g8.json").read_text()))
        self.assertTrue(self.green("g7"))

    def test_cut_on_a_group_lets_in_what_shares_a_file_with_it(self):
        self.heads[8] = self.pr(8, "lib.rs", "eight")   # no conflict with PR 1 or 2
        self.github[8] = on_github(self.heads[8])
        with mock.patch.object(group, "HERE", self.wt / "a/b"):
            cut = lambda **kv: group.cut(types.SimpleNamespace(**{**dict(name="g8", members=["4", "8"], window=True, on="g7", after=None, share=[], hosted_red_ok=[], subject=None, queue=True, post=True), **kv}))
            self.assertEqual(cut(), 2)   # there is no g7
            self.ends(self.check("g7", [1, 2])[1])
            self.assertEqual(cut(), 0)
            d = json.loads((self.tmp / "state/groups/g8.json").read_text())
            self.assertEqual((d["on"], d["window"], [m["pr"] for m in d["members"]]), ("g7", True, [4, 8]))
            job, = self.lanes.glob("smk-g8-*.cmd")
            self.assertIn("checkout -q --detach %s" % self.g(self.src, "rev-parse", "develop"), job.read_text())   # the tools are develop's
            group.ended("g7", "is not green", True)
            self.assertEqual(cut(name="g9", members=["5", "6"]), 2)


class Red(Bed):
    def find(self):
        smoke.GROUP.clear()
        self.ran.clear()
        return smoke.guarded(group.find, self.args("find"))

    def test_only_the_failed_test_looks_for_the_member_and_the_rest_gets_one_full_check(self):
        self.broken = {"m::b": {"4.rs"}}
        f = self.spec(list(self.heads))
        group.write(f, {**json.loads(f.read_text()), "window": True, "share": ["1.rs"]})
        self.assertEqual(smoke.guarded(smoke.lane, self.args(group=str(f))), 1)
        self.assertEqual(self.queued(), ["smk-g7-0123abcd-find.cmd"])
        self.assertEqual((self.lanes / self.queued()[0]).stat().st_mtime, 0)
        self.assertEqual(subprocess.run(["bash", "-n", str(self.lanes / self.queued()[0])]).returncode, 0)
        self.assertIn("red, looking for the member: test-one", self.last()[1][1])
        self.assertEqual(self.windows, [])
        (self.lanes / self.queued()[0]).unlink()
        self.assertEqual(self.find(), 1)
        self.assertTrue(self.ran)
        for r in self.ran:
            self.assertRegex(r, r"--no-run$|-- --exact m::b$")
        state, text = self.last()[4]
        self.assertEqual(state, "failure")
        self.assertIn("found in group g7 and fails on develop with this PR alone: test-one", text)
        name, = self.queued()
        self.assertRegex(name, r"^smk-g7b-[0-9a-f]{8}\.cmd$")
        self.assertEqual([m["pr"] for m in json.loads((self.tmp / "state/groups/g7b.json").read_text())["members"]], [1, 2, 3, 5, 6])
        self.assertIn("g7b.json", (self.lanes / name).read_text())
        self.assertTrue(json.loads((self.tmp / "state/groups/g7b.json").read_text())["window"])   # the rest is asked for the same
        self.assertEqual(json.loads((self.tmp / "state/groups/g7b.json").read_text())["share"], ["1.rs"])
        for n in (1, 2, 3, 5, 6):
            self.assertIn("queued on aftermath in group g7b", self.last()[n][1])
        self.assertEqual(len(list(self.lanes.glob("*.grouped"))), 5)
        self.assertTrue((self.lanes / ("smk-pr4-%s.superseded" % self.heads[4][:8])).exists())

    def test_a_red_suite_is_said_when_it_happens_and_not_only_at_the_end(self):
        self.broken = {"m::b": {"2.rs"}}
        plan = smoke.paths.plan([])
        plan["suites"] = [{"crate": c, "args": "test -p %s --lib" % c, "window_args": None} for c in ("one", "two")]
        seen, real = [], self.run_

        def run(cmd, log, *a):   # what everybody can see when the next suite starts
            if "two" in cmd and not seen:
                seen.append((self.last()[1], json.loads((self.tmp / "state/groups/g7.json").read_text()).get("red"), (self.tmp / "red.log").read_text()))
            return real(cmd, log, *a)
        with mock.patch.object(smoke, "run", run):
            self.assertEqual(self.lane([1, 2]), 1)
        (status, red, log), = seen
        self.assertEqual(status, ("pending", "g7, 2 members: RED so far: test-one; the rest still runs"))
        self.assertEqual(red, ["test-one: m::b"])
        self.assertRegex(log, r"^\d{4}-\d\d-\d\d \d\d:\d\d:\d\d RED smokeg7-0123abcd test-one: m::b\n$")
        self.assertIn("red, looking for the member: test-one", self.last()[1][1])   # and the end still has the last word

    def test_a_lane_shards_red_is_said_while_the_checks_own_shard_still_runs(self):
        done = self.tmp / "q/done"
        done.mkdir()
        listed = "failures:\n    m::x\n\ntest result: FAILED. 4 passed; 1 failed; 0 ignored\nEXIT 101 2026-12-24 05:00:00\n"
        for name, text in (("s1", listed), ("s2", "test result: ok. 5 passed; 0 failed; 0 ignored\nEXIT 0 2026-12-24 05:00:00\n"), ("s3", listed)):
            (done / (name + ".log")).write_text(text)
        for known, want in (({}, ["s1", "s3"]), ({("one", "m::x"): ("#1", 1)}, [])):   # one whose repair is on develop runs again by itself first
            reds = smoke.Reds(types.SimpleNamespace(post=True), self.out, "f" * 40)
            with mock.patch.object(reds.over, "wait", lambda s: False), mock.patch.object(smoke, "post", lambda *a: self.posts.append(a[:3])):
                reds.watch({"crate": "one", "jobs": [(n, []) for n in ("s0", "s1", "s2", "s3")]}, known)
            self.assertEqual(reds.said, want)
            reds.end()
            reds.say("late", [])
            self.assertEqual(reds.said, want)   # nothing is "pending" after the result

    def test_a_test_that_waited_for_a_listed_one_is_not_said_either(self):
        open_ = {("one", "m::x"): ("#1", 1)}
        for tests, held, want in ((["m::x"], {}, True), (["m::x", "m::w"], {"m::w": "m::x"}, True), (["m::x", "m::w"], {}, False),
                                  (["m::x", "m::w"], {"m::w": "m::other"}, False), ([], {}, False),
                                  (["w%d" % i for i in range(smoke.HELD_UP_MAX + 1)], {"w%d" % i: "m::x" for i in range(smoke.HELD_UP_MAX + 1)}, False)):
            self.assertEqual(smoke.may_be_settled(open_, "one", tests, held), want, (tests, held))

    def test_a_red_that_cannot_be_noted_does_not_end_the_check(self):
        reds = smoke.Reds(types.SimpleNamespace(post=True), self.out, "f" * 40)
        posts = []
        with mock.patch.object(smoke, "GROUP", {"name": "gone"}), mock.patch.object(smoke, "post", lambda *a: posts.append(a[2])):
            reds.say("s1", ["m::b"])
            reds.say("s2", [])
        self.assertEqual(posts, ["RED so far: s1; the rest still runs", "RED so far: s1, s2; the rest still runs"])

    def test_window_tests_that_fail_under_a_system_window_are_not_the_prs_failure(self):
        (self.out / "logs").mkdir(parents=True, exist_ok=True)
        st = {"sha": "f" * 40, "target": str(self.tmp), "window_tests": ["test -p one --test macos_a"], "start": 0}
        args = (types.SimpleNamespace(wt=str(self.tmp), post=False), self.out, st, None, [], "r1", 0, 0)
        posts = []
        with mock.patch.object(smoke, "run", lambda *a: (101, 1)), mock.patch.object(smoke, "tests_run", lambda f: 1), \
                mock.patch.object(smoke, "post", lambda *a: posts.append(a[1:3])):
            with mock.patch.object(smoke, "cover_reason", lambda: "a window of X covers the test area; not touched"):
                self.assertRaisesRegex(smoke.Covered, "of X covers.*seen before that: window tests macos_a", smoke.run_window, *args)
            self.assertEqual(posts, [])
            with mock.patch.object(smoke, "cover_reason", lambda: ""):
                self.assertEqual(smoke.run_window(*args), 1)
                self.assertEqual(posts[-1][0], "failure")
                # nothing in the way, but somebody at the machine: the failure is said, not waited away
                with mock.patch("runner.hid_idle_s", lambda: 5), mock.patch.object(smoke, "wait_for", lambda *a: self.fail("it waited")), \
                        mock.patch.object(smoke.subprocess, "Popen", lambda *a, **k: self.fail("the driver started")), \
                        mock.patch.object(smoke, "known_checks", lambda wt, c: (c, [])):
                    self.assertEqual(smoke.run_window(*args[:4], ["a1"], *args[5:]), 1)
                self.assertEqual(posts[-1], ("failure", "window tests macos_a; then stopped: the machine is in use"))
            # they passed, and somebody is at the machine for the whole wait: the phase goes back to the queue
            with mock.patch.object(smoke, "run", lambda *a: (0, 1)), mock.patch.object(smoke.parse, "window_test_faults", lambda *a: []), \
                    mock.patch("runner.hid_idle_s", lambda: 5), mock.patch.object(smoke, "wait_for", mock.Mock(side_effect=smoke.Deadline("in use"))):
                (self.out / "logs/window-test-0.log").write_text("")
                self.assertRaisesRegex(smoke.Covered, "in use", smoke.run_window, *args[:4], ["a1"], *args[5:])

    def test_nobody_is_judged_when_no_single_member_explains_it(self):
        for broken, then, why in (({"m::b": {"1.rs", "3.rs"}}, None, "no single member fails it"), ({"m::b": set()}, None, "fails on develop too"),
                                  ({"m::b": {"1.rs"}}, {}, "passes on the second run")):
            with self.subTest(why):
                for f in self.lanes.glob("smk-*"):
                    f.unlink()
                self.broken = broken
                self.assertEqual(self.lane([1, 2, 3]), 1)
                (self.lanes / "smk-g7-0123abcd-find.cmd").unlink()
                self.broken = broken if then is None else then
                self.assertEqual(self.find(), 1)
                self.all_back([1, 2, 3], why)

    def test_a_member_is_named_only_when_it_fails_twice_and_develop_passes_twice(self):
        for flip in ([4], []):   # the set of members whose second answer differs from its first
            with self.subTest(flip):
                for f in self.lanes.glob("smk-*"):
                    f.unlink()
                self.broken = {"m::b": {"4.rs"}}
                self.assertEqual(self.lane([1, 2, 3, 4]), 1)
                (self.lanes / "smk-g7-0123abcd-find.cmd").unlink()
                times = []

                def run(cmd, log, *a):
                    here = sorted(int(p.stem) for p in self.wt.glob("[1-9].rs"))
                    rc = self.run_(cmd, log, *a)
                    if "--exact" in cmd and here == flip:
                        times.append(1)
                        if len(times) == 2:
                            return (0 if rc[0] else 101), 1.0
                    return rc
                with mock.patch.object(smoke, "run", run):
                    self.assertEqual(self.find(), 1)
                self.assertEqual(len(times), 2)
                self.all_back([1, 2, 3, 4], "it fails only sometimes")

    def test_a_crash_or_a_red_window_phase_gives_every_member_its_own_check_back(self):
        self.log = "running 2 tests\nerror: test failed (signal: 11)\n"
        self.assertEqual(self.lane([1, 2]), 1)
        self.all_back([1, 2], "FAIL app")
        for f in self.lanes.glob("smk-*"):
            f.unlink()
        self.log = None
        self.assertEqual(self.lane([1, 2]), 0)
        smoke.post(smoke.GROUP["commit"], "failure", "real window FAIL a2_chrome_boots", True)
        self.all_back([1, 2], "real window FAIL a2_chrome_boots")

    def test_what_failed_is_read_from_the_logs(self):
        logs = self.tmp / "logs"
        logs.mkdir()
        said = lambda names, cargo: "failures:\n%s\ntest result: FAILED. 0 passed; %d failed; 0 ignored\n%s" % (
            "".join("    %s\n" % n for n in names), len(names), "\nerror: 1 target failed:\n" if cargo else "")
        (logs / "test-one.log").write_text(said(["m::a"], True))
        (logs / "x-two-s1.log").write_text(said(["m::c", "m::d"], False))
        (logs / "test-three.log").write_text("error: could not compile `three`\n")
        (logs / "test-four.log").write_text("killed\n")
        two = {"step": "test-two", "sharded": True, "failed": ["x-two-s1 rc 101"]}
        ask = lambda *failed: group.probes({"failed": list(failed), "results": [two]}, self.tmp)
        self.assertEqual(ask("test-one", "x-two-s1 rc 101", "test-three", "app", "build-two rc 101", "build-window-one"),
                         [{"crate": "one", "tests": ["m::a"]}, {"crate": "two", "tests": ["m::c", "m::d"]}, {"crate": "three"}, {}, {"crate": "two"}, {"crate": "one"}])
        for f in ("test-four", "test-one (0 tests ran)", "suites (0 tests ran)", "x-two-s1 ran 3 of 4 tests", "build-two: no lib test binary"):
            self.assertIsNone(ask("test-one", f), f)


class After(Bed):
    """A red group's repair: the group goes on as g7b, on the same commit of develop, and only what the repair can change runs again."""
    SUITES = [{"crate": c, "args": "test -p %s" % c, "window_args": "test -p %s --test macos_x" % c if c == "two" else None} for c in ("one", "two", "three")]

    def setUp(self):
        self.real_plan = smoke.paths.plan   # before the bed puts its own there
        super().setUp()
        uses = {"one": {"one", "two"}, "two": {"two"}, "three": {"three"}}   # two uses one

        def plan(files, *a, **k):
            at = set().union(*(uses.get(f.split("/")[1], set()) if f.startswith("crates/") else set(uses) for f in files))
            return {**{k: [] for k in ("stages", "tip_gate", "touched", "edited")}, "workspace": False, "smoke": ["suites", "startup", "realwindow"],
                    "suites": [dict(s) for s in self.SUITES if s["crate"] in at]}
        p = mock.patch.object(smoke.paths, "plan", plan)
        p.start()
        self.addCleanup(p.stop)
        e = mock.patch.dict(os.environ, {"GATE_ARTIFACT_DIR": str(self.tmp)})
        e.start()
        self.addCleanup(e.stop)
        (self.tmp / "q/done").mkdir()

    def red_group(self):
        self.broken = {"m::b": {"2.rs"}}
        self.assertEqual(self.lane([1, 2, 3]), 1)   # only -p one runs tests here that can fail (run_)
        self.assertEqual(json.loads((self.out / "smoke.json").read_text())["failed"], ["test-one"])
        self.broken = {}
        smoke.GROUP.clear()
        self.ran.clear()

    def repair(self, n, name, text="repaired"):
        self.old = self.heads[n]
        self.g(self.src, "checkout", "-q", "--detach", self.old)
        (self.src / name).parent.mkdir(parents=True, exist_ok=True)
        self.heads[n] = self.commit(name, text)
        self.g(self.src, "update-ref", "refs/pull/%d/head" % n, self.heads[n])
        self.g(self.src, "checkout", "-q", "develop")
        self.github[n] = on_github(self.heads[n])

    def last(self):   # the repaired member's old head heard something too
        by = {h: n for n, h in self.heads.items()}
        return {by[sha]: (state, desc) for sha, state, desc in self.posts if sha in by}

    def goes_on(self, *members, **kv):
        self.assertEqual(Cut.cut(self, *(members or (1, 2, 3)), **{**dict(name="g7b", after="g7"), **kv}), 0, self.said)
        job, = [q for q in self.queued() if q.startswith("smk-g7b")]
        (self.lanes / job).unlink()
        self.out = self.tmp / job[len("smk-"):-len(".cmd")].replace("g7b", "smokeg7b")
        rc = smoke.guarded(smoke.lane, self.args(group=str(self.tmp / "state/groups/g7b.json")))
        return rc, [r.removeprefix("cargo ") for r in self.ran if r.startswith("cargo test") and "--no-run" not in r]

    def test_a_repair_in_one_crates_tests_runs_that_crate_and_the_window_again_and_every_record_says_so(self):
        self.red_group()
        self.commit("later.rs", "develop went on")   # the group stays on the commit it was tested on
        self.repair(2, "crates/one/tests/pixels.rs")
        rc, ran = self.goes_on()
        self.assertEqual((rc, ran), (0, ["test -p one --no-fail-fast"]))
        st = json.loads((self.out / "smoke.json").read_text())
        self.assertGreater(len(st["window"]), 5)   # startup and the whole window set, on the new tree
        self.assertEqual(st["window_tests"], ["test -p two --test macos_x"])
        self.assertEqual(self.windows, [1])
        self.assertIn("g7b, 3 members: suites from g7, same tree but for 1 test file; ", self.last()[1][1])
        smoke.post(st["sha"], "success", "2 tests + startup + RW smoke green in 9m", True)
        d = json.loads((self.tmp / "state/groups/green/g7b.json").read_text())
        old = json.loads((self.tmp / "smokeg7-0123abcd/smoke.json").read_text())["group"]
        self.assertEqual({k: d["after"][k] for k in ("name", "tree", "log", "red", "delta", "tests_only", "again", "suites")}, {
            "name": "g7", "tree": old["tree"], "log": str(self.tmp / "smokeg7-0123abcd/logs"), "red": ["one"], "delta": ["crates/one/tests/pixels.rs"],
            "tests_only": True, "again": ["one"], "suites": {"two": 2, "three": 2}})
        self.assertEqual((d["suites"], d["suites_from"]), ({"one": 2, "two": 2, "three": 2}, {"two": "g7", "three": "g7"}))
        self.assertEqual((d["base"], [m["head"] for m in d["members"]]), (old["base"], [self.heads[n] for n in (1, 2, 3)]))
        self.assertNotEqual(d["tree"], old["tree"])
        for n in (1, 2, 3):
            state, text = self.last()[n]
            self.assertEqual(state, "success")
            self.assertRegex(text, r"^g7b tree %s .*; suites from g7, same tree but for 1 test file; " % d["tree"][:8])
        self.assertEqual([f.name for f in self.lanes.glob("*.cmd*")], [])   # no search is left, and no member's own check
        self.assertEqual(len(list((self.tmp / "q/done").glob("smk-g7-*-find.superseded"))), 1)

    def test_a_repair_in_the_code_runs_every_crate_that_uses_it(self):
        for name, want in (("crates/one/src/lib.rs", ["one", "two"]), ("crates/three/src/lib.rs", ["one", "three"]), ("build.rs", ["one", "two", "three"]),
                           ("crates/one/tests/macos_w.rs", ["one", "two"])):   # one was red: it always runs
            with self.subTest(name):
                self.doCleanups()
                self.setUp()
                self.red_group()
                self.repair(2, name)
                rc, ran = self.goes_on()
                self.assertEqual((rc, ran), (0, ["test -p %s --no-fail-fast" % c for c in want]))
                self.assertEqual("suites from g7, same tree but for 1 file" in self.last()[1][1], want != ["one", "two", "three"])

    def test_a_test_file_that_other_code_names_is_not_tests_only(self):
        self.commit("crates.rs", 'include!("crates/one/tests/pixels.rs");')
        self.red_group()
        self.repair(2, "crates/one/tests/pixels.rs")
        self.assertEqual(self.goes_on()[1], ["test -p one --no-fail-fast", "test -p two --no-fail-fast"])

    def test_the_real_map_and_test_data_outside_the_crates(self):
        """Crates' tests read data in tools/, docs/ and websuite/, for which the map names no suite: such a change runs them all."""
        p = mock.patch.object(smoke.paths, "plan", self.real_plan)
        p.start()
        self.addCleanup(p.stop)

        def put(name, text):
            (self.src / name).parent.mkdir(parents=True, exist_ok=True)
            return self.commit(name, text)
        md = {"workspace_members": ["one", "two", "three"], "packages": [
            {"id": c, "name": c, "manifest_path": str(self.src / "crates" / c / "Cargo.toml"), "dependencies": [{"name": "one", "path": "x"}] if c == "two" else [],
             "targets": [{"name": c, "kind": ["lib"], "test": True}], "features": {}} for c in ("one", "two", "three")]}
        for c in ("one", "two", "three"):
            put("crates/%s/Cargo.toml" % c, "[package]\nname = \"%s\"\n" % c)
        old = put("crates/one/src/matrix_tests.rs", 'include_str!("../../../docs/layout/NESTED_LAYOUT_MATRIX_2026-10.md")')
        every = {"one", "two", "three"}
        for f, want in (("tools/parity_oracle/flex_float_cases.json", every), ("docs/diagnostics/2026-12-23/gap.json", every), ("websuite/cases/a.html", every), ("baselines/x.json", every),
                        ("docs/layout/NESTED_LAYOUT_MATRIX_2026-10.md", every),   # one's test includes it
                        ("docs/GATES.md", {"three"}), ("scripts/gate/tip.py", {"three"}), ("trench/plan.toml", {"three"}), (".github/workflows/x.yml", {"three"}),
                        ("crates/one/src/a.rs", every), ("crates/two/src/a.rs", {"two", "three"}), ("crates/two/tests/a.rs", {"two", "three"}), ("nobody/knows.txt", every)):
            with self.subTest(f):
                self.g(self.src, "checkout", "-q", "--detach", old)
                new = put(f, "changed")
                pl = smoke.paths.plan(["Cargo.toml"], self.src, metadata=md)
                self.assertEqual({s["crate"] for s in pl["suites"]}, every)
                args = {s["crate"]: s["args"] for s in pl["suites"]}
                a = {"name": "g7", "tree": old, "log": "x", "red": ["three"], "suites": {"one": 2, "two": 2}, "args": dict(args), "settled": []}
                smoke.GROUP.clear()
                smoke.GROUP.update(tree=new, after=dict(a))
                self.assertEqual({s["crate"] for s in group.rest(pl, self.src, md)["suites"] if s["args"]}, want)
                self.assertEqual(set(smoke.GROUP["after"]["suites"]), every - want)
        smoke.GROUP.update(tree=new, after={**a, "tree": new})
        with self.assertRaisesRegex(RuntimeError, "nothing differs from g7"):
            group.rest(pl, self.src, md)
        self.g(self.src, "checkout", "-q", "--detach", old)
        new = put("docs/a.md", "changed")   # two's command is another one now: nothing to take over
        smoke.GROUP.update(tree=new, after={**a, "args": {**args, "two": "test -p two --lib --bins"}})
        self.assertEqual({s["crate"] for s in group.rest(pl, self.src, md)["suites"] if s["args"]}, {"two", "three"})
        smoke.GROUP.clear()

    def test_the_same_heads_do_not_run_again_and_a_trial_leaves_the_old_group_alone(self):
        self.red_group()
        self.assertEqual(Cut.cut(self, 1, 2, 3, name="g7b", after="g7"), 1)
        self.assertIn("nothing differs from g7", self.said[-1])
        self.repair(2, "crates/one/tests/pixels.rs")
        find, = self.lanes.glob("smk-g7-*-find.cmd")
        left = [self.tmp / (find.name[:-len("-find.cmd")] + p) for p in ("-wt", "-target", "-tool")]
        for d in left:
            d.mkdir()
        self.assertEqual(Cut.cut(self, 1, 2, 3, name="g7b", after="g7", post=False), 0)
        self.assertTrue(find.exists() and all(d.exists() for d in left))
        self.assertNotIn("ended", json.loads((self.tmp / "state/groups/g7.json").read_text()))
        for q in self.lanes.glob("smk-g7b-*"):
            q.unlink()
        (self.tmp / "state/groups/g7b.json").unlink()
        self.assertEqual(Cut.cut(self, 1, 2, 3, name="g7b", after="g7"), 0)
        self.assertFalse(find.exists() or any(d.exists() for d in left))   # the search job would have cleared them up
        self.assertIn("goes on as g7b", json.loads((self.tmp / "state/groups/g7.json").read_text())["ended"])

    def test_it_goes_on_only_after_a_check_whose_suites_ran_to_the_end(self):
        self.said = []
        self.assertEqual(Cut.cut(self, 1, 2, name="g7b", after="g7"), 2)
        self.assertIn("g7 has no check whose suites ran to the end with a red", self.said)
        self.red_group()
        f = self.out / "smoke.json"
        was = json.loads(f.read_text())
        for change, why in (({"failed": ["test-one", "app"]}, "red for more than its tests: app"), ({"group": {**was["group"], "on": {"name": "g6"}}}, "stands on another group"),
                            ({"failed": []}, "no check whose suites ran")):
            f.write_text(json.dumps({**was, **change}))
            self.assertEqual(Cut.cut(self, 1, 2, 3, name="g7b", after="g7"), 2)
            self.assertIn(why, self.said[-1])
        f.write_text(json.dumps(was))
        (self.lanes / "running/smk-g7-0123abcd-find.cmd").write_text("")
        self.assertEqual(Cut.cut(self, 1, 2, 3, name="g7b", after="g7"), 1)
        self.assertIn("a job of it still runs", self.said[-1])
        self.assertEqual(len(list(self.lanes.glob("*.grouped"))), 3)   # nothing was touched

    def test_a_repair_that_is_red_again_looks_for_its_member(self):
        self.red_group()
        self.repair(2, "crates/one/tests/pixels.rs")
        self.broken = {"m::b": {"2.rs"}}
        self.assertEqual(self.goes_on()[0], 1)
        self.assertEqual(len([q for q in self.queued() if q.startswith("smk-g7b-") and q.endswith("-find.cmd")]), 1)


class SharedFiles(Bed):
    LIB = "use a::b;\n\nmod one;\n\nfn f() {}\n\nmod two;\n\nfn g() {}\n\nmod three;\n"

    def two(self, file, was, first, second):
        """What `choose` says of two PRs that turn `was` into first and second: "" or why the second is out."""
        (self.src / file).parent.mkdir(parents=True, exist_ok=True)
        self.commit(file, was)
        heads = {n: self.pr(n, file, t) for n, t in ((21, first), (22, second))}
        self.g(self.wt, "fetch", "-q", "origin", "+develop:refs/remotes/origin/develop")
        ins, outs, _ = group.choose(self.wt, self.g(self.src, "rev-parse", "develop"), [{"pr": n, "kind": "full"} for n in heads],
                                    {n: on_github(h) for n, h in heads.items()})
        self.assertEqual([m["pr"] for m in ins][:1], [21])
        return outs[0][1] if outs else ""

    def test_two_members_may_add_mod_lines_to_the_engines_lib_rs(self):
        first = self.LIB.replace("mod one;\n", "mod one;\n// its tests\n#[cfg(test)]\nmod one_tests;\n")
        for second, ok in ((self.LIB + "#[cfg(all(test, unix))]\n// why\npub(crate) mod new_tests; // here\n", True), (self.LIB.replace("mod three;\n", ""), True),
                           (self.LIB + "mod inline {\n}\n", False), (self.LIB + "#[path = \"x.rs\"]\nmod x;\n", False),
                           (self.LIB.replace("fn g() {}", "#[cfg(test)]\nfn g() {}"), False), (self.LIB.replace("fn g() {}", "fn g() { f() }"), False),
                           (self.LIB + "mod x;\nfn h() {}\n", False), (self.LIB + '#[path = "tests/x.rs"]\nmod x;\n', False),
                           (self.LIB + '#[path = "tests/x.rs"]\n#[cfg(all(test, feature = "headless"))]\nmod x;\n', True),
                           (self.LIB + '#[cfg(test)]\n// why\n#[path = "tests/x.rs"]\nmod x;\n', True),
                           (self.LIB + '#[cfg(not(test))]\n#[path = "tests/x.rs"]\nmod x;\n', False), (self.LIB + '#[cfg(any(test, unix))]\n#[path = "tests/x.rs"]\nmod x;\n', False),
                           (self.LIB + '#[cfg(test)]\n#[path = "tests/../x.rs"]\nmod x;\n', False), (self.LIB + '#[cfg(test)]\n#[path = "x.rs"]\nmod x;\n', False),
                           (self.LIB + '#[cfg(test)]\n#[path = "tests/x.rs"]\nfn x() {}\n', False)):
            with self.subTest(second[-60:]):
                said = self.two(group.MODULES, self.LIB, first, second)
                self.assertEqual(said, "" if ok else "touches %s, as #21 does" % group.MODULES)
                self.assertEqual(bool(self.two(group.MODULES, self.LIB + "\n", second + "\n", first + "\n")), not ok)   # in either order

    def test_a_tests_only_pr_may_register_tests_there_and_nothing_else(self):
        was = self.LIB + '\n#[cfg(target_os = "macos")]\nmod prod;\n'
        (self.src / group.MODULES).parent.mkdir(parents=True)
        self.commit(group.MODULES, was)
        for now, ok in ((was.replace("mod two;\n", ""), False), (was.replace('target_os = "macos"', "any()"), False), (was + "mod x_tests;\n", False),
                        (was + "#[cfg(unix)]\nmod x_tests;\n", False), (was + "#[cfg(test)]\nmod x_tests;\n", True),
                        (was + '#[cfg(all(test, unix))]\n#[path = "tests/x.rs"]\nmod x_tests;\n', True)):
            with self.subTest(now[-60:]):
                head = self.pr(23, group.MODULES, now)
                ins, outs, _ = group.choose(self.wt, self.g(self.src, "rev-parse", "develop"), [{"pr": 23, "kind": "test"}], {23: on_github(head, labels=())})
                self.assertEqual(len(ins), int(ok))
                self.assertIn("" if ok else "is not tests only", "" if ok else outs[0][1])

    def test_code_beside_an_attribute_on_one_line_is_a_change_to_the_code(self):
        for line in ("#[cfg(unix)] fn slipped() {} #[cfg(unix)]", '#[cfg(unix)] #[path = "z.rs"] #[cfg(unix)]', "#[cfg(all(test, unix))] fn slipped() {} #[cfg(all(test, unix))]"):
            with self.subTest(line):
                self.assertIn("touches", self.two(group.MODULES, self.LIB, "// top\n" + self.LIB, self.LIB + line + "\nmod x;\n"))
                self.commit(group.MODULES, "")

    def test_a_test_module_that_loses_its_cfg_is_a_change_to_the_code(self):
        was = self.LIB + '#[cfg(test)]\n#[path = "tests/x.rs"]\nmod x;\n'
        self.assertIn("touches", self.two(group.MODULES, was, "// top\n" + was, was.replace("#[cfg(test)]\n", "")))

    def test_the_groups_file_leaves_a_shared_file_out_only_when_every_change_to_it_is_exempt(self):
        tests = '#[cfg(test)]\n#[path = "tests/x.rs"]\nmod x;\n'
        for old, new, listed in (("mod one;\n", "mod one;\nmod more;\n", []), ("a::b", "a::c", [group.MODULES])):
            with self.subTest(listed):
                was = "// %d\n" % len(listed) + self.LIB
                self.two(group.MODULES, was, was.replace(old, new), was + tests)
                self.heads = {n: self.g(self.src, "rev-parse", "refs/pull/%d/head" % n) for n in ((21, 22) if not listed else (21,))}
                self.github = {n: on_github(h) for n, h in self.heads.items()}
                self.assertEqual(self.lane(list(self.heads)), 0)
                self.assertEqual(len(smoke.GROUP["members"]), len(self.heads))
                self.assertEqual(smoke.GROUP["files"], listed)
                self.g(self.src, "checkout", "-q", "develop")

    def test_a_conflict_in_a_shared_file_still_keeps_one_out_and_other_files_keep_the_rule(self):
        add = lambda n: self.LIB.replace("mod one;\n", "mod one;\nmod %s;\n" % n)
        self.assertIn("conflicts with", self.two(group.MODULES, self.LIB, add("x"), add("y")))
        self.assertEqual(self.two(group.NOTES, self.LIB, "top\n" + self.LIB, self.LIB + "end\n"), "")
        self.assertIn("touches crates/other/src/lib.rs", self.two("crates/other/src/lib.rs", self.LIB, add("x"), self.LIB + "mod y;\n"))


class Cut(Bed):
    def cut(self, *members, **kv):
        self.said = []
        with mock.patch.object(group, "HERE", self.wt / "a/b"), mock.patch("builtins.print", lambda *a, **k: self.said.append(" ".join(map(str, a)))):
            return group.cut(types.SimpleNamespace(**{**dict(name="g7", members=[str(m) for m in members], window=False, on=None, after=None, share=[], hosted_red_ok=[], subject=None, queue=True, post=True), **kv}))

    def test_a_member_with_a_red_hosted_suite_needs_a_reason_and_the_records_keep_it(self):
        self.github[2] = on_github(self.heads[2], checks={"hosted rustkit-engine": "FAILURE"})
        self.assertEqual(self.cut(3, 2), 1)
        self.assertIn("OUT  #2 red on a hosted machine: rustkit-engine (--hosted-red-ok PR=REASON takes it)", self.said)
        for bad in ("2", "2=", "2= ", "9=fonts", "=fonts"):
            self.assertEqual(self.cut(3, 2, hosted_red_ok=[bad]), 2, bad)
        self.assertEqual(self.queued(), [])
        self.assertEqual(self.cut(3, 2, hosted_red_ok=["2=Linux's fonts, a=b", "3=nothing is red"]), 0)
        self.assertIn("#3 has no red hosted suite: its reason is not kept", self.said)
        f = self.tmp / "state/groups/g7.json"
        said = lambda file: [(m.get("hosted_red_ok"), m.get("hosted_red")) for m in json.loads(file.read_text())["members"]]
        self.assertEqual(said(f), [(None, None), ("Linux's fonts, a=b", ["rustkit-engine"])])
        (self.lanes / "running/smk-g7-0123abcd.cmd").write_text("")
        self.assertEqual(smoke.guarded(smoke.lane, self.args("lane", group=str(f))), 0)   # its check reads GitHub again
        smoke.post(smoke.GROUP["commit"], "success", "9 tests", True)
        self.assertEqual(said(f.parent / "green/g7.json"), said(f))

    def test_it_queues_one_job_in_the_first_ones_place_and_parks_their_own(self):
        for n in (1, 2, 3):
            self.own_check(n)
        self.assertEqual(self.cut(3, 2, queue=False), 0)
        self.assertEqual((len(self.queued()), self.posts), (3, []))   # only a look
        self.assertEqual(self.cut(3, 2), 0)
        job, own = self.queued()
        self.assertRegex(job, r"^smk-g7-[0-9a-f]{8}\.cmd$")
        self.assertIn("smk-pr1-", own)
        self.assertEqual((self.lanes / job).stat().st_mtime, 1002)
        self.assertEqual(subprocess.run(["bash", "-n", str(self.lanes / job)]).returncode, 0)
        text = (self.lanes / job).read_text()
        self.assertIn('smoke.py" lane --group %s ' % (self.tmp / "state/groups/g7.json"), text)
        self.assertEqual(text.count("statuses/"), 2)
        self.assertEqual(text.count(".grouped"), 2)
        self.assertEqual({s for s, _ in self.last().values()}, {"pending"})
        self.assertEqual(self.cut(1, 4), 2)   # the name is taken

    def test_the_same_file_a_running_check_and_a_sixth_member_stay_out(self):
        self.heads[8] = self.pr(8, "1.rs", "x")
        self.heads[7] = self.pr(7, "7.rs")
        self.github.update({n: on_github(self.heads[n]) for n in (7, 8)})
        (self.lanes / "running" / self.own_check(2).name).write_text("")
        self.assertEqual(self.cut(1, 8, 2), 1)   # one left: no group
        self.assertIn("OUT  #8 touches 1.rs, as #1 does", self.said)
        self.assertIn("OUT  #2 its own check is running", self.said)
        (self.lanes / "running" / self.own_check(2).name).unlink()
        self.assertEqual(self.cut(*range(1, 8)), 0)
        self.assertIn("OUT  #6 the group is full (5)", self.said)

    def test_one_alone_is_a_group_when_it_was_asked_for_alone(self):
        self.assertEqual(self.cut(1, subject="network and privacy"), 0)
        self.assertEqual(len([q for q in self.queued() if q.startswith("smk-g7-")]), 1)
        spec = json.loads((self.tmp / "state/groups/g7.json").read_text())
        self.assertEqual(([m["pr"] for m in spec["members"]], spec["subject"]), ([1], "network and privacy"))
        (self.lanes / "running" / self.own_check(2).name).write_text("")
        self.assertEqual(self.cut(2, name="g8"), 1)
        self.assertEqual(self.said[-1], "no group")

    def test_whatever_stops_the_queueing_leaves_the_queue_as_it_was(self):
        own = [self.own_check(n).name for n in (1, 2)]
        with mock.patch.object(group.smoke_poll, "clone_source", side_effect=ValueError("no checkout")), self.assertRaises(ValueError):
            self.cut(1, 2)
        self.assertEqual(self.queued(), own)
        self.assertFalse((self.tmp / "state/groups/g7.json").exists())
        with mock.patch.object(group.smoke_poll, "post_status", side_effect=subprocess.TimeoutExpired("gh", 60)):
            self.assertEqual(self.cut(1, 2), 0)   # GitHub hears of it when the job starts
        self.assertEqual([n[:7] for n in self.queued()], ["smk-g7-"])
        self.assertEqual(len(list(self.lanes.glob("*.grouped"))), 2)

    def test_a_pr_is_in_one_group_at_a_time_and_back_frees_the_members_of_a_dead_one(self):
        for n in (1, 2):
            self.own_check(n)
        self.assertEqual(self.cut(1, 2), 0)
        self.assertEqual(self.cut(1, 3, 4, name="g8", queue=False), 0)
        self.assertIn("OUT  #1 is in g7", self.said)
        a = types.SimpleNamespace(name="g7", post=True)
        self.assertEqual(group.give_back(a), 2)   # its job still waits
        job, = [f for f in self.lanes.glob("smk-g7-*.cmd")]
        window = self.tmp / "q" / "smokeg7-0123abcd-w2.cmd"
        job.rename(window)
        self.assertEqual(group.give_back(a), 2)   # nor in its window phase
        window.unlink()
        self.assertEqual(self.cut(1, 3, 4, name="g8", queue=False), 0)
        self.assertIn("OUT  #1 a group that is gone parked its own check: group.py back", self.said)
        self.assertEqual(group.give_back(a), 0)
        self.all_back([1, 2], "g7's job is gone")

    def test_back_also_tells_a_member_that_had_no_check_of_its_own(self):
        self.own_check(1)
        self.assertEqual(self.cut(1, 2, 3), 0)
        next(self.lanes.glob("smk-g7-*.cmd")).unlink()
        self.posts.clear()
        with mock.patch.object(group.smoke_poll, "status_of", lambda sha: {"state": "failure" if sha == self.heads[3] else "pending"}):
            self.assertEqual(group.give_back(types.SimpleNamespace(name="g7", post=True)), 0)
        self.assertEqual({n: s for n, (s, _) in self.last().items()}, {1: "pending", 2: "error"})   # 3 has heard its result
        self.assertIn("queue it by itself", self.last()[2][1])

    def test_back_frees_the_parked_checks_even_when_github_does_not_answer(self):
        for n in (2, 4):
            self.own_check(n)
        self.assertEqual(self.cut(1, 2, 3, 4), 0)
        next(self.lanes.glob("smk-g7-*.cmd")).unlink()
        (self.lanes / "running" / self.own_check(3).name).write_text("")   # queued by hand since, and running
        (self.lanes / self.own_check(3).name).unlink()
        with mock.patch.object(group.smoke_poll, "status_of", side_effect=ValueError("no answer")):
            self.said = []
            with mock.patch("builtins.print", lambda *a, **k: self.said.append(" ".join(map(str, a)))):
                self.assertEqual(group.give_back(types.SimpleNamespace(name="g7", post=True)), 0)
        self.assertEqual([n[:7] for n in self.queued()], ["smk-pr2", "smk-pr4"])
        self.assertIn("#1 has no check in the queue; its status is unknown (no answer)", self.said)
        self.assertIn("#3 has its own check", self.said)

    def test_a_file_moved_into_the_tests_is_not_tests_only(self):
        self.commit("src.rs", "a\nb\nc\n")
        self.g(self.src, "checkout", "-q", "--detach", "develop")
        (self.src / "tests").mkdir()
        self.g(self.src, "mv", "src.rs", "tests/src.rs")
        self.g(self.src, "commit", "-q", "-m", "move")
        self.heads[9] = self.g(self.src, "rev-parse", "HEAD")
        self.g(self.src, "update-ref", "refs/pull/9/head", self.heads[9])
        self.g(self.src, "checkout", "-q", "develop")
        self.github[9] = on_github(self.heads[9])
        self.assertEqual(self.cut(1, 2, "9:test", queue=False), 0)
        self.assertIn("OUT  #9 is not tests only (src.rs): it needs r1-clear", self.said)

    def test_a_squash_member_keeps_its_kind_and_an_unknown_kind_is_refused(self):
        self.assertEqual(self.cut(1, "2:squash", window=True), 0)
        self.assertTrue(json.loads((self.tmp / "state/groups/g7.json").read_text())["window"])
        self.assertEqual([m["kind"] for m in json.loads((self.tmp / "state/groups/g7.json").read_text())["members"]], ["full", "squash"])
        self.assertEqual(self.cut(3, "4:sqash", name="g8"), 2)

    def test_a_tests_only_pr_changes_only_tests(self):
        self.heads.update({9: self.pr(9, "a_tests.rs"), 10: self.pr(10, "src.rs")})
        self.github.update({n: on_github(self.heads[n], labels=()) for n in (9, 10)})
        self.assertEqual(self.cut(1, "9:test", "10:test", queue=False), 0)
        self.assertIn("IN   #9 " + self.heads[9], self.said)
        self.assertIn("OUT  #10 is not tests only (src.rs): it needs r1-clear", self.said)

    def test_a_member_that_changes_a_crate_without_a_test_is_named_but_stays_in(self):
        with mock.patch.object(smoke.paths, "testless", lambda wt, head, files: ["bare"] if head == self.heads[2] and files == ["2.rs"] else []):
            self.assertEqual(self.cut(1, 2, 3), 0)
            self.assertEqual([l for l in self.said if l.startswith("WARNING")], ["WARNING #2 changes bare, which has no test: 0 tests ran is red, and then so is the whole group"])
            self.assertIn("IN   #2 " + self.heads[2], self.said)
            self.assertEqual(smoke.guarded(smoke.lane, self.args("lane", group=str(self.tmp / "state/groups/g7.json"))), 0)
        self.assertEqual(self.cut(4, 5, name="g8", queue=False), 0)
        self.assertEqual([l for l in self.said if l.startswith("WARNING")], [])

    def test_a_check_says_at_its_start_that_a_crate_without_a_test_will_make_it_red(self):
        said = []
        with mock.patch.object(smoke.paths, "testless", lambda wt, sha, files: ["bare", "none"] if (sha, files) == (self.heads[2], ["2.rs"]) else []), \
                mock.patch.object(smoke, "post", lambda sha, state, desc, on: said.append(desc)):
            smoke.guarded(smoke.lane, self.args("lane", pr=2, sha=self.heads[2]))
        self.assertEqual(said[:2], ["running: build and suites", "running: build and suites; will end red: no test in bare, none"])

    def test_members_may_change_a_file_that_is_named_and_everyone_hears_who_does(self):
        text = lambda top, end: "%s\n%send%s\n" % (top, "x\n" * 20, end)
        self.commit("a.rs", text("", ""))
        self.commit("b.rs", text("", ""))
        self.g(self.src, "checkout", "-q", "develop")
        for n, files in ((11, {"a.rs": text("eleven", "")}), (12, {"a.rs": text("", "twelve"), "b.rs": text("twelve", "")}), (13, {"b.rs": text("", "thirteen")})):
            self.g(self.src, "checkout", "-q", "--detach", "develop")
            for name, t in files.items():
                self.heads[n] = self.commit(name, t)
            self.g(self.src, "update-ref", "refs/pull/%d/head" % n, self.heads[n])
            self.g(self.src, "checkout", "-q", "develop")
            self.github[n] = on_github(self.heads[n])
        self.assertEqual(self.cut(11, 12, 13, queue=False), 0)
        self.assertIn("OUT  #12 touches a.rs, as #11 does", self.said)
        self.assertEqual([l for l in self.said if l.startswith("NEEDS")], ["NEEDS --share a.rs: #11 #12", "NEEDS --share b.rs: #12 #13"])   # all at once, also what #13, which is in, shares with #12
        self.assertEqual(self.cut(11, 12, 13, share=["a.rs"]), 0)   # the other file keeps the rule
        self.assertIn("OUT  #13 touches b.rs, as #12 does", self.said)
        self.assertIn("SHARED a.rs: #11 #12", self.said)
        f = self.tmp / "state/groups/g7.json"
        self.assertEqual(json.loads(f.read_text())["share"], ["a.rs"])
        for state in ("success", "failure"):
            smoke.GROUP.clear()
            self.assertEqual(smoke.guarded(smoke.lane, self.args(group=str(f))), 0)
            self.assertEqual((smoke.GROUP["shared"], smoke.GROUP["files"]), ({"a.rs": [11, 12]}, ["a.rs", "b.rs"]))
            smoke.post(smoke.GROUP["commit"], state, "the end", True)
            self.assertIn("shared a.rs 11+12; the end", self.last()[12][1])
            if state == "success":
                self.assertEqual(json.loads((f.parent / "green/g7.json").read_text())["shared"], {"a.rs": [11, 12]})
        self.assertEqual(self.cut(1, 2, share=["a.rs"], name="g8"), 0)
        self.assertIn("SHARED a.rs: by no two of them", self.said)
        self.assertNotIn("share", json.loads((f.parent / "g8.json").read_text()))

    def test_a_conflict_in_a_named_file_keeps_the_later_one_out(self):
        self.heads.update({11: self.pr(11, "1.rs", "one"), 12: self.pr(12, "1.rs", "two")})
        self.github.update({n: on_github(self.heads[n]) for n in (11, 12)})
        self.assertEqual(self.cut(11, 12, 2, share=["1.rs"], queue=False), 0)
        self.assertIn("OUT  #12 conflicts with develop or a member before it", self.said)

    def test_the_lanes_runner_knows_its_names(self):
        text = (GATE / "aftermath_lanes.sh").read_text()
        full, shard = re.search(r"\[\[ \$1 =~ (\^smk\S+) \]\]", text)[1], re.search(r"^SHARD_RE='(.*)'", text, re.M)[1]
        for n in ("smk-pr12-0123abcd", "smk-g7-0123abcd", "smk-g7b-0123abcd", "smk-g7-0123abcd-find"):
            self.assertTrue(re.search(full, n), n)
        self.assertFalse(re.search(full, "smk-grid-1"))
        for n in ("smoke12-0123abcd", "smokeg7b-0123abcd"):
            self.assertTrue(re.search(shard, smoke.shard_name(Path(n), "89abcdef", "rustkit-engine", 1)), n)
            self.assertFalse(re.search(shard, n + "-w"))


if __name__ == "__main__":
    unittest.main()
