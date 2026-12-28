#!/usr/bin/env python3
"""The gate's chrome board stage (scripts/gate/stages.py): a row's state comes from chrome_board.py's own rule.

Until 2026-12-25 it read a field `green` that board.json never had, with green as the default: "board green 42/42" was
printed for a run whose BOARD.md said 40/42.

Pure Python standard library only (script-guards CI lane).
Run: python3 scripts/tests/test_gate_board.py
"""
import json
import sys
import unittest
import unittest.mock as mock
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_gate_rulings import Base, gate, stages  # noqa: E402

GREEN = {"page": "chrome", "state": "default", "size": "1280x800", "status": "ok", "pixel_diff_pct": 0.267, "geometry_diffs": 9, "join_failures": 0}
BY_GEOMETRY = {**GREEN, "state": "address_focused", "pixel_diff_pct": 0.511, "geometry_diffs": 0}
RED = {**BY_GEOMETRY, "geometry_diffs": 9}   # the same pixels: only the geometry rule made it green
NAME = "chrome/address_focused/1280x800"


class Board(Base):
    def judge(self, head, base=None, movers=()):
        """stage_board on a head board.json with these rows, a base bank with those, and these RustKit byte changes."""
        def run(ctx, arm, binary):
            self.write(ctx.dir / "board-head", head)
            return {}
        if base is not None:
            self.write(self.store.bank(self.ctx.batch.previous), base)
        attributed = mock.Mock(return_value=True)
        with mock.patch.multiple(stages, board_run=run, board_diff=lambda a, b: list(movers), attribute=attributed):
            ok = stages.stage_board(self.ctx)
        self.assertEqual(attributed.called, bool(movers))
        return ok

    @staticmethod
    def write(folder, rows):
        folder.mkdir(parents=True, exist_ok=True)
        if rows is not None:
            (folder / "board.json").write_text(json.dumps({"rows": rows}))

    def test_one_red_row_that_was_green_on_the_base_is_red(self):
        self.assertFalse(self.judge([GREEN, RED], [GREEN, BY_GEOMETRY]))
        self.assertIn("board green 1/2", self.times())
        self.assertIn("RED board row %s: 0.511 %% pixels, 9 geometry differences (green on the base: 0.511 %% pixels, 0 geometry differences)" % NAME, self.times())
        self.assertNotIn("chrome/default", self.times())

    def test_a_red_row_stays_red_when_every_mover_is_explained(self):
        self.assertFalse(self.judge([RED], [BY_GEOMETRY], movers=[{"row": NAME, "why": "layout beyond 8 ulps"}]))

    def test_green_rows_by_either_rule_are_green(self):
        self.assertTrue(self.judge([GREEN, BY_GEOMETRY], [GREEN, BY_GEOMETRY]))
        self.assertIn("board green 2/2", self.times())
        self.assertNotIn("RED", self.times())

    def test_a_row_red_on_the_base_too_is_named_not_red(self):
        self.assertTrue(self.judge([GREEN, RED], [GREEN, RED]))
        self.assertIn("board green 1/2", self.times())
        self.assertIn("board row %s: red on the base too" % NAME, self.times())

    def test_a_red_row_the_base_does_not_answer_for_is_red(self):
        for base, why in ((None, "the base is not known: board.json has no readable rows"), ([GREEN], "a new row")):
            self.assertFalse(self.judge([GREEN, RED], base), why)
            self.assertIn(why, self.times())

    def test_a_capture_that_failed_is_red(self):
        failed = {**GREEN, "status": "rustkit_failed", "pixel_diff_pct": None, "geometry_diffs": None}
        del failed["join_failures"]   # chrome_board.summarize writes it for scored rows only
        self.assertFalse(self.judge([failed], [GREEN]))
        self.assertIn("rustkit_failed", self.times())

    def test_a_missing_field_or_file_is_never_green(self):
        rows = [[{k: v for k, v in GREEN.items() if k != f}] for f in GREEN]
        for head in rows + [None, []]:
            (self.ctx.dir / "board-head/board.json").unlink(missing_ok=True)
            self.assertFalse(self.judge(head, [GREEN]), head)
            self.assertIn("RED board: not judged", self.times().splitlines()[-1])

    def test_chrome_board_writes_every_field_the_gate_asks_for(self):
        import chrome_board
        row = mock.Mock(page="chrome", state="default", size="1280x800", width=1280, height=800)
        ok = chrome_board.summarize(row, {"status": "ok", "pixels": {"diffPercent": 0.2}, "geometry": {"geometry_failures": 0, "join_failures": 0},
                                          "chromium": {"status": "ok"}, "rustkit": {"status": "ok"}})
        failed = chrome_board.summarize(row, {"status": "rustkit_failed", "chromium": {"status": "ok"}, "rustkit": {"status": "timeout"}})
        path = self.tmp / "board.json"
        path.write_text(json.dumps({"rows": [ok, {**failed, "state": "other"}]}))
        self.assertEqual([green for green, _ in stages.board_states(path).values()], [True, False])

    def test_a_stage_run_again_does_not_read_the_last_runs_rows(self):
        self.write(self.ctx.dir / "board-head", [GREEN])
        with mock.patch.object(type(self.ctx), "sh", lambda *a, **k: 2):   # refused: nothing written
            self.assertFalse(stages.stage_board(self.ctx))
        self.assertIn("RED board: not judged", self.times())

    def test_the_bank_keeps_the_rows_for_the_next_run(self):
        self.write(self.ctx.dir / "board-head", [GREEN])
        self.ctx.save({"config": self.ctx.batch.digest, "done": [n for n, _, _ in stages.stages(self.ctx.batch)], "results": {}})
        self.assertEqual(gate.main(["--store", str(self.tmp / "store"), "bank", str(self.cfg)]), 0)
        self.assertEqual(stages.board_states(self.store.bank(9) / "board.json")["chrome/default/1280x800"][0], True)


if __name__ == "__main__":
    unittest.main()
