#!/usr/bin/env python3
"""GATE-RULINGS (scripts/gate/rulings.py): ruled board, campaign and anim movers, kept outside the batch file.

Batch 265 (2026-12-20): the board had no way to accept a ruled mover, and editing the batch file to say so
changed its digest, so the run dir refused to resume. These cases pin the file's format, that a ruled mover
neither stops the stage nor waits, that the file is read fresh (a resume sees it), that it is not part of the
config digest, and that `bank` keeps it.

Pure Python standard library only (script-guards CI lane).
Run: python3 scripts/tests/test_gate_rulings.py
"""
import json
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

GATE = Path(__file__).resolve().parents[1] / "gate"
sys.path.insert(0, str(GATE))
import config  # noqa: E402
import gate  # noqa: E402
import rulings  # noqa: E402
import runner  # noqa: E402
import stages  # noqa: E402
from store import Store  # noqa: E402

SHA_A, SHA_B = "a" * 40, "b" * 40
BATCH = """
number = 9
base = "%s"
base_tree = "%s"
worktree = "/nonexistent/wt"
[[member]]
pr = 1
head = "%s"
movers = "none"
""" % (SHA_A, SHA_B, SHA_A)
RULING = """
[[ruling]]
stage = "board"
key = "news/x/1280x800"
reason = "toward Chrome 148 (judged on the PR)"
"""


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="gate_rulings_"))
        self.store = Store(self.tmp / "store")
        (self.tmp / "store" / "rulings").mkdir(parents=True)
        cfg = self.tmp / "batch9.toml"
        cfg.write_text(BATCH)
        self.cfg = cfg
        self.ctx = runner.Ctx(config.load(cfg), self.store, self.store.run_dir(9))

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def rule(self, text):
        (self.tmp / "store" / "rulings" / "batch9.toml").write_text(text)

    def times(self):
        return self.ctx.times.read_text() if self.ctx.times.exists() else ""


class Format(unittest.TestCase):
    def test_a_ruling_needs_stage_key_and_reason(self):
        self.assertEqual(rulings.parse(RULING), [rulings.Ruling("board", "news/x/1280x800", "toward Chrome 148 (judged on the PR)")])
        for bad in ('[[ruling]]\nstage = "board"\nkey = "k"\n',                        # no reason
                    '[[ruling]]\nstage = "wpt"\nkey = "k"\nreason = "r"\n',            # not a ruled stage
                    '[[ruling]]\nstage = "board"\nkey = "k"\nreason = "r"\nby = "x"\n',  # unknown key
                    RULING + RULING,                                                   # ruled twice
                    'ruling = 3\n', 'not toml ['):
            with self.assertRaises(rulings.RulingsError, msg=bad):
                rulings.parse(bad)

    def test_no_file_is_no_rulings(self):
        self.assertEqual(rulings.load(Path("/nonexistent/rulings.toml")), [])


class Attribute(Base):
    def run_attr(self, movers):
        bins = {"base": {}, "1": {m["row"]: 1 for m in movers}}   # every mover changes at member #1
        return stages.attribute(self.ctx, "board", movers, lambda arm, binary: bins["base" if arm == "attr-base" else "1"],
                                lambda a, b: [{"row": k} for k in sorted(set(a) | set(b)) if a.get(k) != b.get(k)])

    def test_an_unruled_mover_at_a_movers_none_member_is_red(self):
        self.assertFalse(self.run_attr([{"row": "news/x/1280x800", "why": "frame"}]))
        self.assertIn("RED board mover news/x/1280x800", self.times())

    def test_a_ruled_mover_is_logged_ruled_and_the_stage_stays_green(self):
        self.rule(RULING)
        self.assertTrue(self.run_attr([{"row": "news/x/1280x800", "why": "frame"}]))
        self.assertIn("RULED board mover news/x/1280x800", self.times())
        self.assertIn("toward Chrome 148", self.times())
        self.assertNotIn("RED", self.times())

    def test_a_ruling_on_one_row_does_not_cover_another(self):
        self.rule(RULING)
        self.assertFalse(self.run_attr([{"row": "news/x/1280x800"}, {"row": "news/y/1280x800"}]))
        self.assertIn("RED board mover news/y/1280x800", self.times())

    def test_an_unused_ruling_is_named(self):
        self.rule(RULING + '[[ruling]]\nstage = "board"\nkey = "news/z/1280x800"\nreason = "expected"\n')
        self.assertTrue(self.run_attr([{"row": "news/x/1280x800"}]))
        self.assertIn("RULING UNUSED: board news/z/1280x800", self.times())

    def test_the_file_is_read_fresh_so_a_resume_sees_a_ruling_added_after_the_red(self):
        self.assertFalse(self.run_attr([{"row": "news/x/1280x800"}]))
        self.rule(RULING)
        self.assertTrue(self.run_attr([{"row": "news/x/1280x800"}]))

    def test_a_run_dirs_own_file_wins_over_the_batch_file(self):
        self.rule('[[ruling]]\nstage = "board"\nkey = "other"\nreason = "r"\n')
        own = runner.Ctx(self.ctx.batch, self.store, self.tmp / "store" / "runs" / "batch9b")
        (self.tmp / "store" / "rulings" / "batch9b.toml").write_text(RULING)
        self.assertEqual([r.key for r in own.rulings()], ["news/x/1280x800"])


class Anim(Base):
    def test_a_ruled_anim_fixture_is_not_red(self):
        import anim
        rows = [("red", "%-18s candidate capture failed where develop's ran (failed A 0 B 2)" % "spinner"),
                ("judge", "%-18s anim relayouts A 4 B 9; final frame differs" % "fade")]
        real = anim.run_leg
        anim.run_leg = lambda *a, **k: rows
        try:
            self.rule('[[ruling]]\nstage = "anim"\nkey = "spinner"\nreason = "fixture retired on develop"\n')
            self.assertTrue(stages.stage_anim(self.ctx))
        finally:
            anim.run_leg = real
        t = self.times()
        self.assertIn("RULED anim spinner", t)
        self.assertIn("NOTE-JUDGE anim fade", t)
        self.assertNotIn("RED", t)


class Fingerprint(Base):
    def test_a_rulings_file_does_not_change_the_batch_digest(self):
        before = config.load(self.cfg).digest
        self.rule(RULING)
        self.assertEqual(config.load(self.cfg).digest, before)


class Bank(Base):
    def test_bank_keeps_the_rulings_beside_the_baselines(self):
        self.rule(RULING)
        st = {"config": self.ctx.batch.digest, "done": [n for n, _, _ in stages.stages(self.ctx.batch)], "results": {}}
        self.ctx.save(st)
        rc = gate.main(["--store", str(self.tmp / "store"), "bank", str(self.cfg)])
        self.assertEqual(rc, 0)
        self.assertEqual((self.store.bank(9) / "rulings.toml").read_text(), RULING)

    def test_bank_refuses_a_malformed_rulings_file(self):
        self.rule("[[ruling]]\nstage = 'board'\n")
        st = {"config": self.ctx.batch.digest, "done": [n for n, _, _ in stages.stages(self.ctx.batch)], "results": {}}
        self.ctx.save(st)
        self.assertEqual(gate.main(["--store", str(self.tmp / "store"), "bank", str(self.cfg)]), 1)
        self.assertFalse(self.store.bank(9).exists())


if __name__ == "__main__":
    unittest.main()
