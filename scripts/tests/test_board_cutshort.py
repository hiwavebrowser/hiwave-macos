#!/usr/bin/env python3
"""BOARD-CUTSHORT: a capture whose settle was cut short is NOT COMPARABLE, never a diff or a mover.

DO-POLY-DROP (12-11): develop's digitalocean replay capture was cut after 8 settle turns (about 3 s each
on a loaded machine) and fell back to its pre-settle frame, from before the cookie banner; the
candidate's settled fully and drew it. The board diff read the 190k-pixel band as a renderer bug.
Every comparison of two captures must name such a pair NOT COMPARABLE with the reason: the
replay board diff (realsite_har.py compare), the gate A/B (stages.ab_site), RS-PAIR (rs_pair.compare)
and the gate's replay verdict.

No browser, no engine: fixture captures and fake parity-capture binaries.
Run by the script guards (`for t in scripts/tests/test_*.py; do python3 "$t"; done`).
"""

import contextlib
import io
import json
import stat
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent.parent
sys.path.insert(0, str(REPO / "scripts"))
sys.path.insert(0, str(REPO / "scripts" / "gate"))

import capture_settle  # noqa: E402
import parse  # noqa: E402
import realsite_har  # noqa: E402
import rs_pair  # noqa: E402
import stages  # noqa: E402

CUT = {"turns": 8, "wall_ms": 5775, "max_turn_ms": 2984, "virtual_ms": 100, "cut_short": True, "fell_back": True}
FULL = {"turns": 108, "wall_ms": 2780, "max_turn_ms": 1917, "virtual_ms": 5000, "cut_short": False, "fell_back": False}


def ppm(level, n=16):
    return b"P6\n4 4\n255\n" + bytes([level]) * 48


def replay_dir(root, site, level, settle):
    d = Path(root) / site
    d.mkdir(parents=True)
    (d / "rustkit.ppm").write_bytes(ppm(level))
    capture = {"status": "ok", "settle_stats": settle} if settle else {"status": "ok"}
    (d / "replay.json").write_text(json.dumps({"status": "ok", "capture": capture}))
    return d


class ReplayBoardDiff(unittest.TestCase):
    """The a1-style board80 diff: two arms' replay captures of one site."""

    def test_a_pair_where_one_side_fell_back_is_not_comparable_not_a_diff(self):
        with tempfile.TemporaryDirectory() as t:
            base = replay_dir(Path(t) / "base", "digitalocean", 244, CUT)
            cand = replay_dir(Path(t) / "cand", "digitalocean", 0, FULL)
            verdict, why = realsite_har.compare_dirs(base, cand)
        self.assertEqual(verdict, "not_comparable")
        self.assertIn("base settle cut short at 100 virtual ms", why)
        self.assertIn("fell back to the pre-settle frame", why)

    def test_a_cut_on_the_candidate_only_is_a_possible_slowdown_not_quiet(self):
        with tempfile.TemporaryDirectory() as t:
            base = replay_dir(Path(t) / "base", "a", 244, FULL)
            cand = replay_dir(Path(t) / "cand", "a", 244, CUT)
            verdict, why = realsite_har.compare_dirs(base, cand)
        self.assertEqual(verdict, "cand_cut")
        self.assertIn("candidate-only cut (possible slowdown)", why)

    def test_compare_exits_2_when_nothing_could_be_compared(self):
        with tempfile.TemporaryDirectory() as t:
            replay_dir(Path(t) / "base", "a", 244, CUT)
            replay_dir(Path(t) / "cand", "a", 0, FULL)
            with contextlib.redirect_stdout(io.StringIO()) as out:
                rc = realsite_har.compare_main(Path(t) / "base", Path(t) / "cand", [])
        self.assertEqual(rc, 2, out.getvalue())
        self.assertIn("nothing could be compared", out.getvalue())

    def test_a_replay_json_whose_root_is_not_an_object_is_read_as_no_record(self):
        with tempfile.TemporaryDirectory() as t:
            for root in ("[]", "null", "3"):
                (Path(t) / "replay.json").write_text(root)
                self.assertIsNone(capture_settle.dir_cut_reason(t))

    def test_full_settles_on_both_sides_are_compared(self):
        with tempfile.TemporaryDirectory() as t:
            base = replay_dir(Path(t) / "base", "a", 244, FULL)
            cand = replay_dir(Path(t) / "cand", "a", 0, None)
            self.assertEqual(realsite_har.compare_dirs(base, cand), ("differ", "16 pixels"))
            same = replay_dir(Path(t) / "same", "a", 244, FULL)
            self.assertEqual(realsite_har.compare_dirs(base, same), ("identical", ""))


class GateAB(unittest.TestCase):
    """stages.ab_site: the batch's 19-site A/B, with fake parity-capture binaries."""

    FAKE = textwrap.dedent("""\
        #!{python}
        import json, pathlib, sys
        args = sys.argv[1:]
        with open(sys.argv[0] + '.argv', 'a') as f:
            f.write(json.dumps(args) + '\\n')
        mode, level = pathlib.Path(sys.argv[0]).name.split('-')
        pathlib.Path(args[args.index('--dump-frame') + 1]).write_bytes(b'P6\\n4 4\\n255\\n' + bytes([int(level)]) * 48)
        out = {{'status': 'ok'}}
        if mode == 'cutpin' or (mode == 'cut' and '--deterministic-clock' not in args):
            out['settle_stats'] = {cut}
        print(json.dumps(out))
        """)

    def bins(self, t, *names):
        out = []
        for n in names:
            p = Path(t) / n
            p.write_text(self.FAKE.format(python=sys.executable, cut=repr(CUT)))
            p.chmod(p.stat().st_mode | stat.S_IXUSR)
            out.append(p)
        return out

    def test_a_cut_capture_is_retried_pinned_and_a_still_cut_one_is_never_a_mover(self):
        with tempfile.TemporaryDirectory() as t:
            a, b = self.bins(t, "ok-255", "cutpin-0")
            line = stages.ab_site(a, b, Path(t), {"id": "digitalocean", "url": "https://x.test/"}, False)
            self.assertIn("NOT COMPARABLE", line)
            self.assertEqual(parse.ab_rows(line), [], "a not-comparable line is no row, so never a mover")
            self.assertEqual([s for s, _ in parse.ab_not_comparable(line)], ["digitalocean"])
            self.assertIn("not comparable 1 (digitalocean)", stages.ab_summary("ab", False, line, 1))
            self.assertEqual(len((Path(t) / "cutpin-0.argv").read_text().splitlines()), 4,
                             "two captures a pass, a pass on each clock")

    def test_a_retry_that_settles_is_compared_on_the_pinned_clock(self):
        with tempfile.TemporaryDirectory() as t:
            a, b = self.bins(t, "ok-255", "cut-0")
            line = stages.ab_site(a, b, Path(t), {"id": "alpha", "url": "https://x.test/"}, False)
            rows = parse.ab_rows(line)
            self.assertEqual(len(rows), 1, line)
            self.assertTrue(rows[0]["mover"], "a real difference on comparable captures still moves")
            self.assertIn("retried on the pinned clock", line)
            argv = [json.loads(l) for l in (Path(t) / "cut-0.argv").read_text().splitlines()]
            self.assertEqual(["--deterministic-clock" in x for x in argv], [False, False, True, True])


    def test_a_candidate_only_cut_is_named_even_when_the_pinned_retry_settles(self):
        with tempfile.TemporaryDirectory() as t:
            a, b = self.bins(t, "ok-255", "cut-255")
            line = stages.ab_site(a, b, Path(t), {"id": "alpha", "url": "https://x.test/"}, False)
            self.assertIn("CANDIDATE-ONLY CUT (possible slowdown)", line)
            self.assertEqual(parse.ab_cand_only(line), ["alpha"])
            self.assertEqual(parse.ab_retried(line), ["alpha"])
            self.assertFalse(parse.ab_rows(line)[0]["mover"], "the pixels match on the pinned retry")
            summary = stages.ab_summary("ab", False, line, 1)
            self.assertIn("retried pinned 1 (alpha)", summary)
            self.assertIn("candidate-only cut 1 (alpha)", summary)
            notes = stages.ab_cut_notes(line, 19)
            self.assertTrue(any(n.startswith("NOTE-JUDGE A/B alpha cut on the candidate only") for n in notes), notes)
            self.assertTrue(any("alpha retried on the pinned clock" in n for n in notes), notes)

    def test_a_base_only_cut_is_retried_without_the_slowdown_mark(self):
        with tempfile.TemporaryDirectory() as t:
            a, b = self.bins(t, "cut-255", "ok-255")
            line = stages.ab_site(a, b, Path(t), {"id": "alpha", "url": "https://x.test/"}, False)
            self.assertNotIn("CANDIDATE-ONLY", line)
            self.assertEqual(parse.ab_retried(line), ["alpha"])

    def test_most_sites_not_comparable_is_a_note_judge(self):
        text = "\n".join("s%d          NOT COMPARABLE (A0 settle cut short at 100 virtual ms)" % i for i in range(10))
        notes = stages.ab_cut_notes(text, 19)
        self.assertTrue(any(n.startswith("NOTE-JUDGE A/B 10 of 19 sites NOT COMPARABLE") for n in notes), notes)
        self.assertFalse(any("of 19 sites" in n for n in stages.ab_cut_notes(text, 25)))


class RsPair(unittest.TestCase):
    def rec(self, settle, passed):
        chk = {"pass": passed}
        rk = {"status": "ok", "settle_stats": settle} if settle else {"status": "ok"}
        return {"id": "digitalocean", "rustkit": rk, "loads": dict(chk), "readable": dict(chk),
                "looks_right": dict(chk)}

    def test_a_base_cut_or_both_cut_is_not_comparable(self):
        for base, cand in ((CUT, FULL), (CUT, CUT)):
            res = rs_pair.compare({"digitalocean": self.rec(base, True)}, {"digitalocean": self.rec(cand, False)})
            self.assertTrue(res["green"], res)
            self.assertEqual(res["lost"], [])
            self.assertEqual(res["not_comparable"], ["digitalocean"])
            self.assertIn("NOT COMPARABLE: base settle cut short", rs_pair.report(res))

    def test_a_cut_on_the_candidate_only_while_the_base_settled_is_lost(self):
        # R2 on #1871: a candidate slow enough to be cut is what RS-PAIR exists to catch.
        res = rs_pair.compare({"digitalocean": self.rec(FULL, True)}, {"digitalocean": self.rec(CUT, False)})
        self.assertFalse(res["green"], res)
        self.assertEqual(res["lost"], ["digitalocean:cut"])
        self.assertIn("candidate-only cut (possible slowdown)", rs_pair.report(res))
        self.assertTrue(rs_pair.report(res).endswith("RS-PAIR RED: lost ['digitalocean:cut']"))

    def test_a_loss_on_full_settles_is_still_lost(self):
        res = rs_pair.compare({"digitalocean": self.rec(FULL, True)}, {"digitalocean": self.rec(None, False)})
        self.assertFalse(res["green"])


class GateReplay(unittest.TestCase):
    def test_a_cut_replay_is_not_comparable_rather_than_identical_or_a_mover(self):
        frames = {("base", 1): "aaa", ("base", 2): "aaa", ("head", 1): "aaa", ("head", 2): "aaa"}
        same, line = stages.replay_verdict("digitalocean", frames, {("base", 2): "settle cut short at 100 virtual ms"})
        self.assertFalse(same)
        self.assertIn("NOT COMPARABLE", line)
        self.assertNotIn("NOTE-JUDGE", line)
        self.assertTrue(stages.replay_verdict("digitalocean", frames)[0])

    def test_a_replay_cut_on_the_head_only_is_a_note_judge(self):
        frames = {("base", 1): "aaa", ("base", 2): "aaa", ("head", 1): "aaa", ("head", 2): "aaa"}
        same, line = stages.replay_verdict("digitalocean", frames, {("head", 1): "settle cut short at 100 virtual ms"})
        self.assertFalse(same)
        self.assertTrue(line.startswith("NOTE-JUDGE replay digitalocean: candidate-only cut (possible slowdown)"), line)


class CutReason(unittest.TestCase):
    def test_reads_a_capture_a_replay_record_and_a_board_record(self):
        self.assertIsNone(capture_settle.cut_reason({"status": "ok"}))
        self.assertIsNone(capture_settle.cut_reason({"settle_stats": FULL}))
        self.assertIn("cut short", capture_settle.cut_reason({"settle_stats": {"cut_short": True}}))
        self.assertIn("fell back", capture_settle.cut_reason({"capture": {"settle_stats": CUT}}))
        self.assertIn("fell back", capture_settle.cut_reason({"rustkit": {"settle_stats": CUT}}))


if __name__ == "__main__":
    unittest.main()
