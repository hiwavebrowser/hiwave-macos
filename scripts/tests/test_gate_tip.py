#!/usr/bin/env python3
"""The tip gate (scripts/gate/tip.py) and what it needs of gate.py: a `tip` member and --keep-going.
No cargo, no browser. Run: python3 scripts/tests/test_gate_tip.py"""
import json
import os
import re
import subprocess
import sys
import tempfile
import time
import types
import unittest
import unittest.mock as mock
from pathlib import Path

GATE = Path(__file__).resolve().parents[1] / "gate"
sys.path.insert(0, str(GATE))
import config  # noqa: E402
import gate  # noqa: E402
import lanes  # noqa: E402
import runner  # noqa: E402
import stages  # noqa: E402
import tip  # noqa: E402
from store import Store  # noqa: E402

A, B, C = "a" * 40, "b" * 40, "c" * 40


def batch(day=False, wt="/nonexistent/wt"):
    return config.parse(tip.config_text(26122122, 265, A, B, C, wt, {"engine": 3801}, day))


def git(cwd, *a):
    return subprocess.run(["git", "-c", "user.email=t@example.invalid", "-c", "user.name=t", "-C", str(cwd), *a],
                          check=True, capture_output=True, text=True).stdout.strip()


class Config(unittest.TestCase):
    def test_a_tip_config_is_one_full_member_on_the_last_green_base(self):
        b = batch()
        self.assertEqual((b.number, b.previous, b.tier, b.floors), (26122122, 265, "full", {"engine": 3801}))
        self.assertTrue(b.members[0].tip)
        self.assertEqual(b.rw_set, "smoke")   # the full real-window set has its own nightly

    ENTRY = ('[[value]]\ncase = "x/one"\nfrom = 68.8542\nto = 98.4375\nmerge = 7\n'
             'why = "https://github.com/hiwavebrowser/hiwave-macos/pull/7#issuecomment-1"\n')

    def test_an_accepted_wpt_value_comes_from_the_commit_under_test_and_never_from_the_machine(self):
        with tempfile.TemporaryDirectory() as d:
            git(d, "init", "-q"); f = Path(d) / tip.ACCEPTED; f.parent.mkdir(parents=True)
            git(d, "commit", "-q", "--allow-empty", "-m", "none")
            f.write_text(self.ENTRY)   # only in the checkout: by hand
            self.assertEqual(tip.accepted_values(Path(d), "HEAD"), [])
            git(d, "add", tip.ACCEPTED); git(d, "commit", "-q", "-m", "one")
            got = tip.accepted_values(Path(d), "HEAD")
            b = config.parse(tip.config_text(26122122, 265, A, B, C, "/nonexistent/wt", {"engine": 3801}, True, got))
            self.assertEqual(b.accepted_moves, [config.AcceptedMove("x/one", 68.8542, 98.4375, got[0]["why"])])
            self.assertEqual((b.stages_skip, b.floors), (list(tip.DAY_SKIP), {"engine": 3801}))
            for bad in (self.ENTRY.replace("merge = 7\n", ""), self.ENTRY.replace("#issuecomment-1", ""), self.ENTRY + 'note = "x"\n'):
                f.write_text(bad); git(d, "commit", "-qam", "bad")
                with self.assertRaisesRegex(RuntimeError, "why"):
                    tip.accepted_values(Path(d), "HEAD")

    def test_only_the_exact_new_value_passes_and_the_run_names_what_it_used(self):
        import parse
        v = {"case": "x/one", "from": 68.8542, "to": 98.4375, "merge": 7, "why": "https://github.com/o/r/pull/7#issuecomment-1"}
        b = config.parse(tip.config_text(26122122, 265, A, B, C, "/nonexistent/wt", {"engine": 3801}, True, [v]))
        wpt = lambda pct: {"cases": [{"id": "x/one", "status": "FAIL", "diff_pct": pct}]}
        with tempfile.TemporaryDirectory() as d:
            ctx = types.SimpleNamespace(batch=b, dir=Path(d), note=lambda *_: None, log=lambda *_: None)
            info = {"number": 26122122, "good": 265, "base": A, "head": C, "landings": [], "day": True, "wall_s": 60, "red": [], "not_run": [],
                    "result": "GREEN", "accepted": [v]}
            (Path(d) / "times.txt").write_text("[00:00:00] GATE START\n")
            for pct, bad, words in ((98.4375, 0, "used"), (98.5, 1, "not used by this run"), (90.0, 1, "not used by this run"), (68.8542, 0, "not used by this run")):
                g = parse.wpt_gate(wpt(68.8542), wpt(pct), accepted=b.accepted_moves)
                self.assertEqual((g["bad"], stages.wpt_judge(ctx, g)), (bad, not bad))
                self.assertIn("x/one: 68.8542 -> 98.4375, merge #7, %s: %s\n" % (v["why"], words), tip.report(Path(d), None, info, {}))
                self.assertEqual(tip.accepted_words(Path(d)), "; 1 accepted WPT value used" if words == "used" else "")

    def test_the_accepted_values_in_the_repository_are_well_formed(self):
        got = tip.accepted_values(GATE.parents[1], "HEAD")
        b = config.parse(tip.config_text(26122122, 265, A, B, C, "/nonexistent/wt", {"engine": 3801}, True, got))
        self.assertEqual([m.case for m in b.accepted_moves], [v["case"] for v in got])

    def test_an_entry_may_name_a_change_of_status_but_none_out_of_pass(self):
        both = 'from_status = "UNPROVEN"\nto_status = "SKIP"\n'
        with tempfile.TemporaryDirectory() as d:
            git(d, "init", "-q"); f = Path(d) / tip.ACCEPTED; f.parent.mkdir(parents=True)
            f.write_text(self.ENTRY + both); git(d, "add", tip.ACCEPTED); git(d, "commit", "-q", "-m", "one")
            got = tip.accepted_values(Path(d), "HEAD")
            b = config.parse(tip.config_text(26122122, 265, A, B, C, "/nonexistent/wt", {"engine": 3801}, True, got))
            self.assertEqual(b.accepted_moves, [config.AcceptedMove("x/one", 68.8542, 98.4375, got[0]["why"], "UNPROVEN", "SKIP")])
            self.assertEqual(tip.move_words(got[0]), "UNPROVEN 68.8542 -> SKIP 98.4375")
            for bad in (self.ENTRY + 'to_status = "SKIP"\n', self.ENTRY + both.replace("UNPROVEN", "PASS")):
                f.write_text(bad); git(d, "commit", "-qam", "bad")
                with self.assertRaisesRegex(RuntimeError, "why"):
                    tip.accepted_values(Path(d), "HEAD")

    def test_the_day_run_leaves_out_the_campaign_and_the_board(self):
        night, day = ([n for n, _, _ in stages.stages(batch(d))] for d in (False, True))
        self.assertEqual([n for n in night if n not in day], ["campaign", "board"])

    def test_the_suites_for_every_other_crate_are_for_the_tip_only(self):
        b = batch()
        here = [n for n, _, _ in stages.stages(b)]
        b.members[0].tip = False
        self.assertEqual(sorted(set(here) - {n for n, _, _ in stages.stages(b)} - set(stages.NIGHTLY_ONLY)), sorted(stages.TIP_ONLY))


class JudgeAgain(unittest.TestCase):
    """`tip.py judge N`: a finished run, red only for WPT, read again with develop's accepted list. Nothing runs."""
    WHY = "https://github.com/hiwavebrowser/hiwave-macos/pull/7#issuecomment-1"
    ENTRY = '[[value]]\ncase = "x/one"\nfrom = 0.0\nto = 0.034\nfrom_status = "%s"\nto_status = "SKIP"\nmerge = 7\nwhy = "' + WHY + '"\n'

    def setUp(self):
        t = tempfile.TemporaryDirectory(); self.addCleanup(t.cleanup)
        self.d = Path(t.name)
        self.wt, up, self.store = self.d / "wt", self.d / "up", Store(self.d / "store")
        up.mkdir(); git(up, "init", "-q", "-b", "develop"); git(up, "commit", "-q", "--allow-empty", "-m", "one")
        subprocess.run(["git", "clone", "-q", str(up), str(self.wt)], check=True)
        self.up, self.rd = up, self.store.run_dir(26122122)
        for p in (self.rd, self.store.bank(265), self.store.config(1).parent, self.d / "state"):
            p.mkdir(parents=True)
        self.cfg = self.store.config(26122122)
        self.cfg.write_text(tip.config_text(26122122, 265, A, B, C, self.wt, {"engine": 3801}, True))
        self.wpt(self.store.bank(265), "UNPROVEN", 0.0); self.wpt(self.rd, "SKIP", 0.034)
        self.done = [n for n, _, _ in stages.stages(config.load(self.cfg)) if n != "wpt"]
        self.put({"red": ["wpt"]})
        (self.rd / "times.txt").write_text("[00:00:00] GATE START\n[00:00:01] RED wpt: a case moved away / lost PASS / the case set changed\n")
        (self.store.root / "tip.json").write_text(json.dumps({"good": 265, "good_sha": A}))
        self.posted = []
        for m in (mock.patch.object(tip, "Store", lambda: self.store), mock.patch.object(tip, "checkout", lambda: self.wt),
                  mock.patch.object(tip, "state_dir", lambda: self.d / "state"),
                  mock.patch.object(tip, "post_status", lambda *a, **k: self.posted.append(a))):
            m.start(); self.addCleanup(m.stop)

    def wpt(self, where, status, pct):
        (where / "wpt.json").write_text(json.dumps({"cases": [{"id": "x/one", "status": status, "diff_pct": pct}]}))

    def put(self, state, **info):
        (self.rd / "state.json").write_text(json.dumps({"config": "old", "done": self.done, "results": {}, **state}))
        (self.rd / "tip.json").write_text(json.dumps({"number": 26122122, "good": 265, "base": A, "head": C, "day": True, "landings": [], "wall_s": 60,
                                                      "report_only": False, "accepted": [], "result": "RED", "red": state["red"], "not_run": [], "solo": {}, **info}))

    def entry(self, status="UNPROVEN"):
        f = self.up / tip.ACCEPTED; f.parent.mkdir(parents=True, exist_ok=True)
        f.write_text(self.ENTRY % status); git(self.up, "add", tip.ACCEPTED); git(self.up, "commit", "-q", "-m", "entry")

    def files(self):
        return {p: p.read_bytes() for p in (*self.rd.glob("*.*"), self.cfg)}

    def test_with_the_entry_on_develop_the_run_is_green_and_the_normal_accept_can_bank_it(self):
        self.entry()
        self.assertEqual(tip.judge(26122122), 0)
        info, st = json.loads((self.rd / "tip.json").read_text()), json.loads((self.rd / "state.json").read_text())
        self.assertEqual((info["result"], info["red"], info["was_red"]), ("GREEN", [], ["wpt"]))
        self.assertEqual((st["red"], sorted(st["done"])), ([], sorted([*self.done, "wpt"])))
        self.assertEqual(st["config"], config.load(self.cfg).digest)
        sha = git(self.up, "rev-parse", "HEAD")
        self.assertIn("Judged again", (self.rd / "report.md").read_text())
        self.assertIn(sha[:9], (self.rd / "report.md").read_text())
        self.assertIn("x/one: UNPROVEN 0.0 -> SKIP 0.034, merge #7, %s: used" % self.WHY, (self.rd / "report.md").read_text())
        self.assertEqual(self.posted[0][:2], (C, "success"))
        self.assertEqual(json.loads((self.store.root / "tip.json").read_text())["good"], 265)   # judging banks nothing
        with mock.patch.object(tip, "bank", lambda store, st, n, head: st.update(good=n) or True):
            self.assertEqual(tip.accept(26122122, self.WHY), 0)

    def test_what_the_list_does_not_clear_leaves_the_run_as_it_was(self):
        for name, prepare in (("no entry", lambda: None),
                              ("another old status", lambda: self.entry("FAIL")),
                              ("another part red too", lambda: (self.entry(), self.put({"red": ["css", "wpt"]}))),
                              ("a part that did not run", lambda: self.put({"red": ["wpt"]}, not_run=["realwindow"])),
                              ("another base by now", lambda: self.put({"red": ["wpt"]}, good=264)),
                              ("the runner failed", lambda: (self.put({"red": ["wpt"]}), (self.rd / "times.txt").write_text("GATE START\nRED wpt: runner rc 3\n"))),
                              ("a green run", lambda: self.put({"red": []}, result="GREEN"))):
            prepare(); before = self.files()
            with self.subTest(name):
                self.assertEqual(tip.judge(26122122), 1)
                self.assertEqual((self.files(), self.posted), (before, []))

    def test_a_pass_that_was_lost_stays_red_whatever_the_list_says(self):
        self.wpt(self.store.bank(265), "PASS", 0.0); self.entry(); before = self.files()
        self.assertEqual((tip.judge(26122122), self.files()), (1, before))


def setUpModule():
    """No stage here waits for the machine to be quiet: beside busy lanes `wait_load` would sleep up to an hour a call."""
    global quiet
    quiet = mock.patch.object(runner, "load1", lambda: 0.0)
    quiet.start()


def tearDownModule():
    quiet.stop()


class KeepGoing(unittest.TestCase):
    def run_stages(self, d, keep_going):
        b = batch()
        b.disk_floor_gb = 0
        ctx = runner.Ctx(b, Store(Path(d) / "store"), Path(d) / "run")
        ctx.wt = Path(d)
        st, ran = ctx.state(), []
        step = gate.make_step(st, b, "9", keep_going)
        side = {"crates": [("js", "light", lambda c: ran.append("js") or False), ("net", "light", lambda c: ran.append("net") or True)]}
        return lanes.run(ctx, side, st, step), st, ran

    def test_a_red_stage_is_recorded_and_the_rest_still_run(self):
        with tempfile.TemporaryDirectory() as d:
            ok, st, ran = self.run_stages(d, True)
            self.assertEqual((ok, ran, st["red"], st["done"]), (True, ["js", "net"], ["js"], ["net"]))

    def test_without_it_a_red_stops_the_lane_as_before(self):
        with tempfile.TemporaryDirectory() as d:
            ok, st, ran = self.run_stages(d, False)
            self.assertEqual((ok, ran), (False, ["js"]))

    def test_a_red_merge_always_stops(self):
        with tempfile.TemporaryDirectory() as d:
            b = batch()
            ctx = runner.Ctx(b, Store(Path(d) / "store"), Path(d) / "run")
            self.assertFalse(gate.make_step(ctx.state(), b, "9", True)(ctx, "merge", lambda c: False))


class TipMember(unittest.TestCase):
    def merge(self, d, on_develop):
        origin, wt = Path(d) / "origin", Path(d) / "wt"
        origin.mkdir()
        git(origin, "init", "-q", "-b", "develop")
        git(origin, "commit", "-q", "--allow-empty", "-m", "base")
        base = git(origin, "rev-parse", "HEAD")
        if not on_develop:
            git(origin, "checkout", "-q", "-b", "side")
        (origin / "a").write_text("tip\n")
        git(origin, "add", "a")
        git(origin, "commit", "-q", "-m", "tip")
        head = git(origin, "rev-parse", "HEAD")
        if on_develop:   # develop moves on after the config was written
            git(origin, "commit", "-q", "--allow-empty", "-m", "later")
        git(Path(d), "clone", "-q", str(origin), str(wt))
        git(wt, "checkout", "-q", "--detach", base)
        git(wt, "config", "user.email", "t@example.invalid")
        git(wt, "config", "user.name", "t")
        run = Path(d) / "run"
        (run / "bins").mkdir(parents=True)
        (run / "parity-capture").write_bytes(b"bin")
        tree = git(wt, "rev-parse", head + "^{tree}")
        (run / "plan.json").write_text(json.dumps({"trees": {"0": tree}}))
        logs, ctx = [], types.SimpleNamespace(wt=wt, dir=run, offline=False, dry=True)
        m = config.Member(0, head)
        m.tip = True
        ctx.batch = types.SimpleNamespace(number=9, previous=8, renderer_warnings=0, base=base,
                                          base_tree=git(wt, "rev-parse", base + "^{tree}"), members=[m])
        ctx.store = types.SimpleNamespace(bank=lambda n: run)
        ctx.log = ctx.note = logs.append
        ctx.cargo = lambda *a, **k: 0

        def pcbank(c, tag):
            (run / "bins" / ("pc-" + tag)).write_bytes(b"bin")
            return True

        def no_github(pr):
            raise AssertionError("a tip member has no PR to ask GitHub about")
        with mock.patch.multiple(stages, gate0=lambda c, t: True, warn_check=lambda *a: True, pcbank=pcbank,
                                 test_builds=lambda *a: True, gh_pr=no_github):
            ok = stages.stage_merge(ctx)
        return ok, logs, git(wt, "rev-parse", "HEAD^{tree}") == tree

    def test_the_tip_is_merged_with_no_pull_request_and_gives_its_own_tree(self):
        with tempfile.TemporaryDirectory() as d:
            ok, logs, same = self.merge(d, True)
            self.assertTrue(ok and same, logs)

    def test_a_commit_that_is_not_on_develop_is_refused(self):
        with tempfile.TemporaryDirectory() as d:
            ok, logs, _ = self.merge(d, False)
            self.assertFalse(ok)
            self.assertTrue(any("not on develop" in l for l in logs), logs)


class EveryCrate(unittest.TestCase):
    """36 crates, rustkit-dom and rustkit-html among them, ran in no gate until 2026-12-24: only a pull request that touched one ran it."""
    ROOT = GATE.parents[1]

    def test_every_crate_of_the_workspace_is_in_one_suite(self):
        import tomllib
        import flaky
        crates = {tomllib.loads((self.ROOT / m / "Cargo.toml").read_text())["package"]["name"]
                  for m in tomllib.loads((self.ROOT / "Cargo.toml").read_text())["workspace"]["members"]}
        named, rest = set(tip.suite_crates().values()), dict((n, a) for n, a, _ in stages.SUITES)["rest"]
        self.assertLessEqual(named, crates)
        self.assertEqual(set(re.findall(r"--exclude (\S+)", rest)), named)
        self.assertIn("rustkit-dom", crates - named)
        self.assertEqual(flaky.flags_only(rest), rest)   # a rerun of its failed tests leaves the same crates out

    def test_an_integration_test_of_a_crate_that_runs_only_its_lib_is_named_or_opens_a_window(self):
        said = " ".join(a for _, a, _ in stages.SUITES)
        lib = {c for n, c in tip.suite_crates().items() if "--lib" in dict((n, a) for n, a, _ in stages.SUITES)[n]}
        self.assertIn("rustkit-engine", lib)
        for c in lib:
            for f in (self.ROOT / "crates" / c / "tests").glob("*.rs"):
                self.assertTrue(f.stem.startswith("macos_") or "--test " + f.stem in said, f)


class Report(unittest.TestCase):
    def test_a_red_suite_names_its_tests_and_the_landings_that_touch_its_crate(self):
        with tempfile.TemporaryDirectory() as d:
            wt, run = Path(d) / "wt", Path(d) / "run"
            wt.mkdir()
            git(wt, "init", "-q", "-b", "develop")
            git(wt, "commit", "-q", "--allow-empty", "-m", "base")
            base = git(wt, "rev-parse", "HEAD")
            for pr, path in ((11, "crates/rustkit-net/a"), (12, "docs/b")):
                git(wt, "checkout", "-q", "-b", "p%d" % pr)
                (wt / path).parent.mkdir(parents=True, exist_ok=True)
                (wt / path).write_text("x\n")
                git(wt, "add", path)
                git(wt, "commit", "-q", "-m", "change")
                git(wt, "checkout", "-q", "develop")
                git(wt, "merge", "-q", "--no-ff", "p%d" % pr, "-m", "Merge pull request #%d from x" % pr, "-m", "title %d" % pr)
            (run / "logs").mkdir(parents=True)
            (run / "times.txt").write_text("[1] GATE START\n[2] RED js (keep going)\n[1] GATE START\n[2] RED net (keep going)\n")
            (run / "state.json").write_text(json.dumps({"red": ["net"]}))
            (run / "logs/net.log").write_text("test a::b ... FAILED\n\nfailures:\n    a::b\n\ntest result: FAILED. 1 passed; 1 failed;\n")
            info = {"number": 1, "good": 2, "base": base, "head": git(wt, "rev-parse", "HEAD"), "day": False,
                    "landings": tip.landings(wt, base, "HEAD"), "wall_s": 60,
                    "result": "RED", "red": ["net"], "not_run": ["wpt"]}
            (run / "logs/net.again.json").write_text(json.dumps({"runs": 5, "passed": {"a::b": 3}}))
            text = tip.report(run, wt, info, {"net": tip.again(run, "net"), "gone": tip.again(run, "gone")})
            self.assertIn("a::b (passed 3 of 5 runs by itself)", text)
            self.assertIn("touch crates/rustkit-net: #11 title 11\n", text)
            self.assertNotIn("RED js", text)
            self.assertIn("Did not run: wpt", text)

    def test_the_floors_are_the_last_green_runs_counts(self):
        self.assertEqual(tip.counts("  count engine: 3801 (floor 3786)\n  count js: 401 (floor 401)\n"), {"engine": 3801, "js": 401})


class Queue(unittest.TestCase):
    def env(self, d):
        p = mock.patch.object(tip, "tip_head", lambda: A)
        p.start()
        self.addCleanup(p.stop)
        return mock.patch.dict(os.environ, {"GATE_QUEUE_DIR": d, "GATE_STATE_DIR": d, "HIWAVE_GATE_STORE": d + "/store"})

    def queued(self, d, slot):
        for j in Path(d).glob("a-gate-tip-*.cmd"):
            j.unlink()
        tip.poll(slot)
        return [j.name for j in Path(d).glob("a-gate-tip-*.cmd")]

    def test_a_waiting_day_gate_does_not_hold_the_night_one_and_a_parked_or_skipped_one_is_ignored(self):
        with tempfile.TemporaryDirectory() as d, self.env(d):
            (Path(d) / "done").mkdir()
            tip.poll("day")
            tip.poll("night")
            self.assertEqual(len(list(Path(d).glob("a-gate-tip-*.cmd"))), 2)
            for j in Path(d).glob("a-gate-tip-*.cmd"):
                j.rename(str(j) + ".parked")
            self.assertEqual(len(self.queued(d, "day")), 1)
            (Path(d) / ("tip-skip-%s-night" % time.strftime("%Y%m%d"))).write_text("lanes needed")
            self.assertEqual(self.queued(d, "night"), [])

    def test_a_day_run_does_not_cover_the_night_set_on_the_same_commit(self):
        self.assertTrue(tip.owed({"last": {"day": A}}, A, day=False))
        self.assertFalse(tip.owed({"last": {"night": A}}, A, day=True))
        self.assertFalse(tip.owed({"last": {"night": A}}, A, day=False))
        self.assertTrue(tip.owed({}, A, day=True))

    def test_a_slot_queues_one_gate_job_once(self):
        with tempfile.TemporaryDirectory() as d, self.env(d):
            (Path(d) / "done").mkdir()
            tip.poll("day")
            tip.poll("day")
            jobs = list(Path(d).glob("*.cmd"))
            self.assertEqual(len(jobs), 1)
            self.assertTrue(jobs[0].name.startswith("a-gate-tip-"))   # a-gate*: the lanes runner holds lane jobs for it
            self.assertIn("run --day", jobs[0].read_text())
            jobs[0].rename(Path(d) / "done" / (jobs[0].stem + ".log"))
            tip.poll("day")
            self.assertEqual(list(Path(d).glob("*.cmd")), [])

    def test_the_stress_nightly_keeps_the_name_the_laptop_trigger_looks_for(self):
        with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {"GATE_QUEUE_DIR": d}):
            (Path(d) / "done").mkdir()
            tip.poll("periodic")
            job = next(Path(d).glob("*.cmd"))
            self.assertRegex(job.name, r"^periodic-\d{4}-\d\d-\d\d-02\.cmd$")
            self.assertIn("periodic.sh nightly", job.read_text())
            self.assertRegex(job.read_text(), r"tip\.py\" window \d{4}-")
            # before every waiting job, and with the times after which it no longer measures
            self.assertEqual(int(job.stat().st_mtime), tip.FRONT)
            first, last = (int(re.search(k + r"=(\d+)", job.read_text())[1]) for k in ("GATE_TIMED_FIRST_BY", "GATE_TIMED_LAST_BY"))
            self.assertEqual([time.strftime("%F %H:%M", time.localtime(t)) for t in (first, last)],
                             [time.strftime("%F ") + h for h in ("03:00", "06:00")])

    def test_the_gate_job_runs_the_waiting_timed_jobs_last_and_keeps_its_own_result(self):
        with tempfile.TemporaryDirectory() as d, self.env(d):
            (Path(d) / "done").mkdir()
            tip.poll("day")
            job = next(Path(d).glob("*.cmd")).read_text()
            for rc in (0, 1, 130, 137, 143):   # 128 and up: a signal ended it: someone stopped the gate; nothing more starts then
                log = Path(d) / "log"
                log.write_text("")
                stubs = 'python() { echo gate >> "%s"; return %d; }; bash() { echo "$2" >> "%s"; }\n' % (log, rc, log)
                p = subprocess.run(["bash", "-c", stubs + job], env={**os.environ, "HOME": d})
                self.assertEqual((p.returncode, log.read_text().split()), (rc, ["gate"] if rc >= 128 else ["gate", "after-tip"] + ["gate"] * (rc == 1)))   # red: then the search


class Timer(unittest.TestCase):
    """The owner's four-hour plan (2026-12-24): fixed runs, one more while the machine is idle, and no run that is missed in silence."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.d = Path(self.tmp.name)
        for p in ("lanes/running", "done", "store/runs"):
            (self.d / p).mkdir(parents=True)
        self.head, self.posts = A, []
        for p in (mock.patch.dict(os.environ, {"GATE_QUEUE_DIR": str(self.d), "GATE_STATE_DIR": str(self.d), "HIWAVE_GATE_STORE": str(self.d / "store")}),
                  mock.patch.object(tip, "tip_head", lambda: self.head),
                  mock.patch.object(tip, "post_status", lambda sha, state, desc, context="tip-gate": self.posts.append((sha, state, desc)))):
            p.start()
            self.addCleanup(p.stop)

    def poll(self, hm, day="2026-12-24"):
        """The jobs a poll at this time queued."""
        before = {f.name for f in self.d.glob("*.cmd")}
        tip.poll(None, time.mktime(time.strptime(day + " " + hm, "%Y-%m-%d %H:%M")))
        return sorted({f.name for f in self.d.glob("*.cmd")} - before)

    def state(self, **st):
        (self.d / "store/tip.json").write_text(json.dumps(st))

    def ran(self, hm, day="2026-12-24"):
        run = self.d / "store/runs/batch26122400"
        run.mkdir(exist_ok=True)
        (run / "tip.json").write_text("{}")
        at = time.mktime(time.strptime(day + " " + hm, "%Y-%m-%d %H:%M"))
        os.utime(run / "tip.json", (at, at))

    def test_every_slot_queues_its_run_first_in_line_and_once(self):
        for hm, name in (("05:00", "0500-day"), ("09:00", "0900-day"), ("13:03", "1300-day"), ("17:50", "1700-day"), ("21:00", "2100-night")):
            with self.subTest(hm):
                self.assertEqual(self.poll(hm), ["a-gate-tip-20261224-%s.cmd" % name])
                f = self.d / ("a-gate-tip-20261224-%s.cmd" % name)
                self.assertEqual(int(f.stat().st_mtime), tip.FRONT)
                self.assertEqual("run --day" in f.read_text(), "day" in name)
                self.assertEqual(self.poll(hm), [])
                f.rename(self.d / "done" / (f.stem + ".log"))
                self.assertEqual(self.poll(hm), [])
        self.assertEqual(self.poll("01:50"), ["periodic-2026-12-24-02.cmd"])

    def test_one_more_line_is_one_more_run(self):
        with mock.patch.dict(tip.SLOTS, {"01:00": "day"}):
            self.assertEqual(self.poll("01:00"), ["a-gate-tip-20261224-0100-day.cmd"])

    def test_a_fixed_run_comes_again_on_the_same_commit_only_without_a_complete_result(self):
        self.state(last={"day": A}, tried=A)
        self.assertEqual(self.poll("13:00"), [])       # complete, red or green
        self.assertEqual(self.poll("21:00"), ["a-gate-tip-20261224-2100-night.cmd"])   # the night set is still owed
        (self.d / "a-gate-tip-20261224-2100-night.cmd").unlink()
        self.state(tried=A)                            # killed, no room, a suite without tests: `last` was not set
        self.assertEqual(self.poll("17:00"), ["a-gate-tip-20261224-1700-day.cmd"])

    def test_it_can_be_skipped_by_hand_by_kind_or_by_time(self):
        (self.d / "tip-skip-20261224-1300").write_text("hand test")
        self.assertEqual(self.poll("13:00"), [])
        self.assertEqual(self.poll("17:00"), ["a-gate-tip-20261224-1700-day.cmd"])

    def test_an_idle_machine_starts_one_between_the_slots(self):
        self.ran("09:40")
        self.assertEqual(self.poll("10:50"), ["a-gate-tip-20261224-1050-idle.cmd"])
        f = self.d / "a-gate-tip-20261224-1050-idle.cmd"
        self.assertIn("run --day --idle", f.read_text())
        self.assertGreater(f.stat().st_mtime, tip.FRONT)   # behind what waits
        self.assertEqual(self.poll("11:10"), [])           # one is there

    def test_what_holds_an_idle_run_back(self):
        lanes = self.d / "lanes"
        def job(p, text="cargo test\n"):
            p.write_text(text)
            self.addCleanup(p.unlink, missing_ok=True)
            return p
        cases = {"last run": lambda: self.ran("10:10"), "same commit": lambda: self.state(tried=A), "gated": lambda: self.state(last={"night": A}),
                 "waiting build": lambda: job(lanes / "w-1.cmd"), "unknown job": lambda: job(lanes / "w-2.cmd", "python3 x.py\n"),
                 "running check": lambda: job(lanes / "running/smk-pr1-0123abcd.cmd", "x\n"), "its window phase": lambda: job(self.d / "smoke1-0123abcd-w.cmd", "x\n"),
                 "timed job": lambda: job(self.d / "c2x-1.cmd", "x\n"), "quiet job": lambda: job(self.d / "m.cmd", ". quiet.sh\n")}
        for name, make in cases.items():
            with self.subTest(name):
                made = make()
                self.assertEqual(self.poll("10:50"), [])
                self.state()
                self.ran("06:00")
                if isinstance(made, Path):
                    made.unlink()
        for hm in ("11:30", "12:00", "23:30", "00:10", "02:30", "04:00"):   # 90 minutes before a slot, and the night
            self.assertEqual([n for n in self.poll(hm) if "idle" in n], [], hm)
        for f in self.d.glob("*.cmd"):
            f.unlink()
        self.head = None
        self.assertEqual(self.poll("10:50"), [])
        self.head = A
        job(lanes / "w-3.cmd", "# no-build\npython3 count.py\n")   # and jobs that build and time nothing do not
        job(self.d / "viz-1.cmd", "python3 look.py\n")
        self.assertEqual(self.poll("10:50"), ["a-gate-tip-20261224-1050-idle.cmd"])

    def test_after_the_nightly_a_run_may_start_before_the_slot_only_with_90_minutes_left(self):
        (self.d / "done/periodic-2026-12-24-02.log").write_text("x\nEXIT 0 2026-12-24 03:10:00\n")
        self.assertEqual([n for n in self.poll("03:20") if "idle" in n], ["a-gate-tip-20261224-0320-idle.cmd"])

    def test_a_run_that_did_not_start_in_an_hour_shows_with_its_reason_once(self):
        self.poll("17:00")
        self.assertEqual(self.posts, [])
        (self.d / "runner.log").write_text("[2026-12-24 16:50:00] run viz-9\n")
        self.poll("17:50")
        self.assertEqual(self.posts, [])
        self.poll("18:00")
        self.poll("18:10")
        self.assertEqual(self.posts, [(A, "error", "NOT STARTED: due at 17:00, behind viz-9 in the queue")])
        log = self.d / "done/a-gate-tip-20261224-1700-day.log"
        log.write_text("START\n[2026-12-24 18:11:00] waits for fonts-9\n")
        self.poll("18:20")
        self.assertEqual(self.posts[-1][2], "NOT STARTED: due at 17:00, waits for fonts-9")
        log.write_text(log.read_text() + "[2026-12-24 18:21:00] tip aaaa against bbbb (bank 1): 2 landings\n")
        self.poll("18:30")
        self.assertEqual(len(self.posts), 2)

    def test_a_slot_nobody_polled_for_shows_too_and_one_that_owes_nothing_does_not(self):
        self.poll("18:30")
        self.assertEqual(self.posts, [(A, "error", "NOT STARTED: due at 17:00, not queued: no poll at that time")])
        self.posts.clear()
        (self.d / "tip-late").unlink()
        self.state(last={"night": A})
        self.poll("18:40")
        self.assertEqual(self.posts, [])

    def test_a_slot_held_back_by_another_run_says_which(self):
        self.poll("13:00")
        self.assertEqual(self.poll("17:00"), [])
        self.poll("18:00")
        self.assertIn((A, "error", "NOT STARTED: due at 17:00, not queued: a-gate-tip-20261224-1300-day.cmd is still queued or running"), self.posts)

    def test_an_idle_run_looks_again_when_its_turn_comes(self):
        now = lambda hm: mock.patch.object(tip.time, "time", lambda: time.mktime(time.strptime("2026-12-24 " + hm, "%Y-%m-%d %H:%M")))
        self.ran("09:40")
        self.poll("10:50")   # its own job is in the queue and does not hold it back
        started = mock.patch.object(tip, "git", side_effect=InterruptedError("it started"))
        with now("11:00"), started, self.assertRaises(InterruptedError):
            tip.run_locked(True, True, {}, idle=True)
        for why, hm, before in (("a fixed run is near", "11:40", lambda: None), ("the last run ended", "11:00", lambda: self.ran("10:20")),
                                ("gated meanwhile", "11:00", lambda: (self.ran("09:40"), self.state(tried=A)))):
            before()
            with self.subTest(why), now(hm), started:
                self.assertEqual(tip.run_locked(True, True, {}, idle=True), 0)
        self.assertEqual(self.posts, [])

    def test_a_run_waits_for_the_builds_that_run_and_never_starts_beside_one(self):
        f = self.d / "lanes/running/w-1.cmd"
        f.write_text("cargo test\n")
        (self.d / "lanes/running/n-1.cmd").write_text("# no-build\ntrue\n")
        (self.d / "lanes/w-2.cmd").write_text("cargo test\n")   # it waits: the lanes hold it
        self.assertEqual(tip.wait_alone(0), ["w-1"])
        f.with_suffix(".beside").write_text("a-gate-tip-20261225-1300-day\n")   # let in while the run waited
        self.assertEqual(tip.wait_alone(0), [])
        self.assertEqual(tip.working(waiting=True), ["w-1", "w-2"])   # a run between the slots waits for it too
        f.with_suffix(".beside").unlink()
        with mock.patch.object(tip.time, "sleep", lambda s: f.unlink()):
            self.assertEqual(tip.wait_alone(60), [])
        f.write_text("cargo test\n")
        with mock.patch.object(tip, "ALONE_S", 0), mock.patch.object(tip, "git", side_effect=AssertionError("it started")):
            self.assertEqual(tip.run_locked(True, True, {}), 3)
        self.assertEqual(self.posts, [(A, "error", "NOT RUN: w-1 still ran after 0 min")])
        self.assertEqual(tip.run_locked(True, True, {}, idle=True), 0)   # an idle run does not wait at all
        self.assertEqual(len(self.posts), 1)

    def test_the_two_ways_to_tell_a_build_agree(self):
        """may_build here and `builds` in aftermath_lanes.sh."""
        sh = (GATE / "aftermath_lanes.sh").read_text()
        fn = sh[sh.index("builds() {"):sh.index("builds_high() {")]
        for text in ("cargo test\n", "# no-build\ntrue\n", "# no-build: reads\n/opt/bin/cargo x\n", "# no-build\nPATH=$HOME/.cargo/bin:$PATH\n", "# no-build\n# cargo\n",
                     "# no-builder\ntrue\n", "x\n", "# no-build\npython3 -c 'run([\"cargo\", \"b\"])'\n", "# no-build\nxcodebuild -v\n", "# no-build\n  rustc\n"):
            f = self.d / "j.cmd"
            f.write_text(text)
            rc = subprocess.run(["bash", "-c", "is_shard() { return 1; }; is_full() { return 1; }\n" + fn + '\nbuilds "$1"', "-", str(f)]).returncode
            self.assertEqual(tip.may_build(text), rc == 0, text)


class Verdict(unittest.TestCase):
    def test_findings_for_a_person_are_never_green(self):
        for line in ("NOTE-JUDGE A/B google: MOVER", "NOTE-JUDGE board mover x changes at ['0']", "RULING IGNORED (correctness: x) y"):
            v = tip.verdict(0, "[1] GATE START\n[2] %s\n[3] GATE DONE\n" % line, [], [])[0]
            self.assertEqual(v, "NEEDS JUDGING", line)
        self.assertEqual(tip.verdict(0, "GATE DONE", [], [])[0], "GREEN")
        self.assertEqual([r for r, s in tip.STATES.items() if s == "success"], ["GREEN"])

    def test_red_wins_and_a_run_with_stages_missing_is_not_finished(self):
        self.assertEqual(tip.verdict(1, "NOTE-JUDGE x", ["js"], [])[0], "RED")
        self.assertEqual(tip.verdict(1, "", [], ["wpt"])[0], "NOT FINISHED")
        self.assertEqual(tip.verdict(1, "RED merge; GATE STOP", [], ["merge", "js"])[:2], ("RED", ["merge"]))

    def test_a_window_nobody_could_use_did_not_run_and_did_not_fail(self):
        self.assertEqual(tip.verdict(1, "HELD rw1: held: the machine was in use", ["realwindow"], []), ("NOT FINISHED", [], ["realwindow"]))
        # its window tests ran before the driver was stopped: their red stands
        both = "RED window tests: macos_live_click did not run\nHELD rw1: held: HID"
        self.assertEqual(tip.verdict(1, both, ["realwindow"], [])[0], "RED")

    HELD = "[1] HELD rw1: held: window part not judged: a system window covers the test area (X); not touched"

    def test_a_system_window_in_the_way_leaves_the_rest_its_verdict_and_is_never_green(self):
        self.assertEqual(tip.verdict(1, self.HELD, ["realwindow"], []), ("NOT FINISHED", [], ["realwindow"]))
        self.assertEqual(tip.verdict(1, self.HELD, ["js", "realwindow"], []), ("RED", ["js"], ["realwindow"]))
        self.assertEqual(tip.window_note(self.HELD, []), "window part not judged: a system window covers the test area")
        self.assertEqual(tip.window_note("HELD rw1: held: the machine was in use for 30 min", []), "")
        with tempfile.TemporaryDirectory() as d:
            (Path(d) / "times.txt").write_text(self.HELD + "\n")
            info = dict(number=1, head="a" * 40, base="b" * 40, good=0, landings=[], day=True, wall_s=60, not_run=["realwindow"])
            fine = tip.report(Path(d), None, {**info, "result": "NOT FINISHED", "red": []}, {})
            bad = tip.report(Path(d), None, {**info, "result": "RED", "red": ["test262"]}, {})
        for text in (fine, bad):
            self.assertIn("**Window part not judged: a system window covers the test area.**", text)
            self.assertNotIn("## RED realwindow", text)
        self.assertIn("Of the other stages, none is red.", fine)
        self.assertNotIn("stopped before its stages ran", fine)
        self.assertIn("## RED test262", bad)
        with tempfile.TemporaryDirectory() as d:   # a finding to judge is shown, but such a run cannot be accepted
            (Path(d) / "times.txt").write_text(self.HELD + "\nNOTE-JUDGE A/B google: MOVER\n")
            text = tip.report(Path(d), None, {**info, "result": "NOT FINISHED", "red": []}, {})
        self.assertIn("NOTE-JUDGE A/B google", text)
        self.assertNotIn("tip.py accept", text)

    def test_a_failed_check_in_a_tip_runs_real_window_is_red(self):
        body = Path(stages.__file__).read_text()
        body = body[body.index("def rw_pass"):body.index("def rw_fail_notes")]
        self.assertIn('if fails and any(getattr(m, "tip", False)', body)


class Run(unittest.TestCase):
    """run() with git, the gate and GitHub replaced: what is banked, remembered and posted."""

    def go(self, d, result_line="", done_all=True, report_only=False, boom=False, floors="  count js: 5 (floor 5)\n", red=()):
        import time
        root = Path(d) / "store"
        (root / "runs/batch265").mkdir(parents=True, exist_ok=True)
        (root / "batches").mkdir(exist_ok=True)
        (root / "runs/batch265/times.txt").write_text(floors)
        (root / "tip.json").write_text(json.dumps({"good": 265, "good_sha": A}))
        wt = Path(d) / "artifacts/tipgate-wt"
        wt.mkdir(parents=True, exist_ok=True)
        if report_only:
            (Path(d) / ("tip-report-only-" + time.strftime("%Y%m%d"))).write_text("x")
        posts, banked = [], []

        def fake_run(cmd, **k):
            if "bank" in cmd:
                banked.append(cmd[3])
            elif "run" in cmd:
                if boom:
                    raise OSError("disk went away")
                n = cmd[3]
                rd = root / "runs" / ("batch" + n)
                rd.mkdir(parents=True)
                names = [s[0] for s in stages.stages(config.load(root / "batches" / ("batch%s.toml" % n)))]
                (rd / "state.json").write_text(json.dumps({"done": [n for n in (names if done_all else names[:3]) if n not in red], "red": list(red)}))
                (rd / "times.txt").write_text("[1] GATE START\n%s\n[2] GATE DONE\n" % result_line)
            return mock.Mock(returncode=0)
        env = {"GATE_STATE_DIR": d, "GATE_QUEUE_DIR": d, "GATE_ARTIFACT_DIR": d + "/artifacts", "HIWAVE_GATE_STORE": str(root)}
        with mock.patch.dict(os.environ, env), mock.patch.object(tip, "git", lambda wt, *a: C if a[0] == "rev-parse" else ""), \
                mock.patch.object(tip.subprocess, "run", fake_run), mock.patch.object(tip, "run_gate", lambda cmd: fake_run(cmd).returncode), mock.patch.object(tip.limits, "get", lambda k: 0), \
                mock.patch.object(tip, "post_status", lambda sha, state, desc, context="tip-gate": posts.append((state, desc))):
            tip.run(False, True)
        return posts, banked, json.loads((root / "tip.json").read_text())

    def test_a_clean_run_is_banked_and_posted_as_success(self):
        with tempfile.TemporaryDirectory() as d:
            posts, banked, st = self.go(d)
            self.assertEqual((posts[0][0], len(banked), st["good_sha"], st["last"]), ("success", 1, C, {"night": C}))

    def test_a_run_with_a_finding_to_judge_is_neither_success_nor_the_next_base(self):
        with tempfile.TemporaryDirectory() as d:
            posts, banked, st = self.go(d, "NOTE-JUDGE A/B google: MOVER")
            self.assertEqual((posts[0][0], banked, st["good_sha"]), ("pending", [], A))
            self.assertIn("NEEDS JUDGING: 1", posts[0][1])

    def test_a_run_that_is_green_by_rerun_is_banked_and_its_status_says_so(self):
        with tempfile.TemporaryDirectory() as d:
            line = "[9] RERUN headless: 2 failed, then passed 5 of 5 runs by themselves (load 12 at the start, 48 at the end): a::b, c::d"
            posts, banked, st = self.go(d, line)
            self.assertEqual((posts[0][0], len(banked)), ("success", 1))
            self.assertIn("; 2 tests failed, then passed 5 reruns (headless)", posts[0][1])
            self.assertLessEqual(len(posts[0][1]), 140)
            text = (Path(d) / "tip-latest.md").read_text()
            self.assertIn("## Green by rerun: headless", text)
            self.assertIn("load 12 at the start, 48 at the end", text)
            self.assertIn("- c::d: no panic text", text)
            self.assertEqual([json.loads(l)["ran"] for l in (Path(d) / "store/repair-list.jsonl").read_text().splitlines()], [True])

    def test_a_report_only_day_sets_no_base_and_posts_no_success(self):
        with tempfile.TemporaryDirectory() as d:
            posts, banked, st = self.go(d, report_only=True)
            self.assertEqual((posts[0][0], banked, st["good"]), ("pending", [], 265))

    def test_an_unfinished_run_is_an_error_and_is_owed_again(self):
        with tempfile.TemporaryDirectory() as d:
            posts, banked, st = self.go(d, done_all=False)
            self.assertEqual((posts[0][0], banked, st.get("last")), ("error", [], None))

    def test_a_suite_that_ran_no_test_is_no_complete_result(self):
        with tempfile.TemporaryDirectory() as d:
            _, _, st = self.go(d, "[9] RED css: NO TESTS ran\n[9] RED css (keep going)")
            self.assertEqual((st.get("last"), st["tried"]), (None, C))

    def test_a_test_file_without_a_test_is_a_red_with_its_name_and_not_owed_again(self):
        with tempfile.TemporaryDirectory() as d:
            posts, _, st = self.go(d, "[9] RED css: no test in tests/gone.rs (off?)\n[9] RED css (keep going)", red=["css"])
            self.assertEqual((posts[0][0], st["last"]), ("failure", {"night": C}))
            self.assertIn("- [9] RED css: no test in tests/gone.rs", (Path(d) / "tip-latest.md").read_text())

    def test_a_crash_in_the_tool_and_missing_floors_say_so(self):
        for kw in ({"boom": True}, {"floors": "nothing\n"}):
            with tempfile.TemporaryDirectory() as d:
                posts, banked, _ = self.go(d, **kw)
                self.assertEqual((posts[0][0], banked), ("error", []))
                self.assertIn("NOT FINISHED", (Path(d) / "tip-latest.md").read_text())


class Window(unittest.TestCase):
    def result(self, d, names, fail=None, seat=(False, False), not_run=0):
        for k in (1, 2):
            (Path(d) / ("rw%d" % k)).mkdir(exist_ok=True)
            rows = [{"check": n, "name": "x", "status": "FAIL" if n == fail else "PASS"} for n in names]
            (Path(d) / ("rw%d" % k) / "result.json").write_text(json.dumps({"seat": {"display_asleep": seat[0], "screen_locked": seat[1]},
                "tally": {"PASS": len(names) - bool(fail), "FAIL": int(bool(fail)), "NOT RUN": not_run}, "assertions": rows}))
        return Path(d)

    def test_the_full_set_passes_fails_shrinks_or_did_not_run(self):
        with tempfile.TemporaryDirectory() as d:
            w = lambda *a, floor=None, **k: tip.window_result(self.result(d, *a, **k), floor)  # noqa: E731
            state, desc, names = w(["a", "b"])
            self.assertEqual((state, desc), ("success", "full real window x2: 2/2, 2/2"))
            self.assertEqual(w(["a", "b"], fail="b")[0], "failure")
            state, desc, _ = w(["a"], floor=names)
            self.assertEqual(state, "pending")
            self.assertIn("1 checks gone: b: x", desc)
            self.assertEqual(w(["a"], seat=(True, False))[0], "error")
            self.assertEqual(w(["a"], not_run=3)[0], "error")


    def test_a_night_with_no_summary_leaves_the_older_nights_status_alone(self):
        with tempfile.TemporaryDirectory() as d, mock.patch.dict(os.environ, {"PER_HOME": d, "HIWAVE_GATE_STORE": d, "GATE_STATE_DIR": d}), \
                mock.patch.object(tip, "Store", return_value=types.SimpleNamespace(root=Path(d))), \
                mock.patch.object(tip, "post_status") as post:
            slot = Path(d) / "periodic" / "2026-12-24-02"
            slot.mkdir(parents=True)
            (slot.parent / "last.json").write_text(json.dumps({"sha": A, "slot": "2026-12-23-02"}))
            self.assertEqual(tip.window("2026-12-24-02"), 1)
            post.assert_not_called()
            (slot / "summary.json").write_text(json.dumps({"develop": B, "not_measured": "too late"}))   # its passes still count
            tip.window("2026-12-24-02")
            self.assertEqual(post.call_args[0][0], B)


class NewWarnings(unittest.TestCase):
    def gate0(self, tip_member, rc=0):
        logs = []
        ctx = types.SimpleNamespace(cargo=lambda *a: rc, log=logs.append, note=logs.append,
                                    batch=types.SimpleNamespace(gate0_warnings=36, members=[types.SimpleNamespace(tip=tip_member)]))
        with mock.patch.object(stages, "warn_check", lambda *a: False):
            return stages.gate0(ctx, "0"), logs

    def test_on_the_tip_they_are_a_finding_and_the_tests_still_run(self):
        ok, logs = self.gate0(True)
        self.assertTrue(ok)
        self.assertEqual(tip.verdict(0, "\n".join(logs), [], [])[0], "NEEDS JUDGING")

    def test_in_a_batch_they_stop_the_merge_as_before_and_a_tip_that_does_not_compile_stops_too(self):
        self.assertFalse(self.gate0(False)[0])
        self.assertFalse(self.gate0(True, rc=101)[0])


class Stopped(unittest.TestCase):
    def test_a_stopped_job_takes_its_gate_and_the_gates_commands_with_it(self):
        import signal
        import time
        with tempfile.TemporaryDirectory() as d:
            pids = Path(d) / "pids"
            child = "import os,subprocess,time;p=subprocess.Popen(['sleep','300']);open(%r,'w').write('%%d %%d'%%(os.getpid(),p.pid));time.sleep(300)" % str(pids)
            job = subprocess.Popen([sys.executable, "-c", "import sys;sys.path.insert(0,%r);import tip;tip.run_gate([sys.executable,'-c',%r])" % (str(GATE), child)])
            end = time.time() + 60
            while not (pids.exists() and pids.read_text()) and time.time() < end:
                time.sleep(0.1)
            job.send_signal(signal.SIGTERM)
            self.assertEqual(job.wait(60), 143)
            for pid in map(int, pids.read_text().split()):
                for _ in range(600):
                    try:
                        os.kill(pid, 0)
                        time.sleep(0.1)
                    except ProcessLookupError:
                        break
                else:
                    os.kill(pid, signal.SIGKILL)
                    self.fail("process %d outlived its job" % pid)

    def test_a_signal_to_the_jobs_shell_stops_the_step_it_is_in_and_starts_no_other(self):
        """The runner knows the job by its shell's pid. The shell waits for what it stopped: until then the lanes stay closed."""
        import signal
        by = (1, 2)
        for job, slow in ((tip.JOB % ("TIP", "", "QUEUE", "SEARCH"), "gate"), (tip.JOB % ("TIP", "", "QUEUE", "SEARCH"), "after"),
                          (tip.PERIODIC % (*by, "n", "TIP", "n"), "gate")):
            for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
                with tempfile.TemporaryDirectory() as d, self.subTest(slow=slow, sig=sig, job=job[12:60]):
                    log, pid = Path(d) / "log", Path(d) / "pid"
                    work = ('#!/bin/bash\necho %s >> "' + str(log) + '"\n[ %s = ' + slow + ' ] || exit 0\n'
                            'trap \'kill $C; sleep 0.5; echo stopped >> "' + str(log) + '"; exit 143\' TERM\n'
                            'sleep 300 & C=$!; echo $C > "' + str(pid) + '.new"; mv "' + str(pid) + '.new" "' + str(pid) + '"; wait\n')
                    bins = Path(d) / ".venvs/gate/bin"
                    bins.mkdir(parents=True)
                    for f, n in ((bins / "python", "gate"), (Path(d) / "periodic.sh", "gate"), (Path(d) / "QUEUE", "after")):
                        f.write_text(work % (n, n))
                        f.chmod(0o755)
                    # a lane job is started in the background, so SIGINT is ignored there, and a shell cannot trap what it inherits ignored
                    p = subprocess.Popen(["bash", "-c", job], env={**os.environ, "HOME": d}, cwd=d, start_new_session=True,
                                         preexec_fn=lambda: [signal.signal(s, signal.SIG_DFL) for s in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP)])
                    end = time.time() + 60
                    while not pid.exists() and time.time() < end:
                        time.sleep(0.05)
                    child = int(pid.read_text())
                    p.send_signal(sig)   # to the shell alone
                    self.assertEqual(p.wait(50), 143)   # its step would go on for 300 s
                    self.assertEqual(log.read_text().split(), (["gate"] if slow == "gate" else ["gate", "after"]) + ["stopped"])
                    with self.assertRaises(ProcessLookupError):
                        os.kill(child, 0)


class Soon(unittest.TestCase):
    def test_a_fixed_run_is_due_soon_in_the_minutes_before_it_and_over_midnight(self):
        def at(hm):
            return time.mktime(time.strptime("2026-12-25 " + hm, "%Y-%m-%d %H:%M"))
        for hm, minutes, want in (("12:39", 20, False), ("12:41", 20, True), ("13:00", 20, True), ("13:01", 20, False), ("23:59", 120, True), ("12:59", 0, False)):
            self.assertEqual(tip.soon(minutes, at(hm)), want, (hm, minutes))


if __name__ == "__main__":
    unittest.main()
