#!/usr/bin/env python3
"""REPLAY-INTERRUPT-DEFAULT: a RustKit capture that passed parity-capture's memory cap
(`--max-rss-mb`) ends as a cut (`"status": "cut", "cut": "memory"`), with `settle_stats`
marked cut short as a timeout cut is. The board names it beside the cut-short sites; it is
not comparable and never a loss (RS-PAIR notes it).

No browser and no network: rows are built by hand.
Run: python3 scripts/tests/test_realsite_memory_cut.py
"""

import sys
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent.parent
sys.path.insert(0, str(REPO / "scripts"))

import realsite_board  # noqa: E402

CUT = {"status": "cut", "cut": "memory", "error": "cut: memory (RSS 4100 MB over the 4096 MB cap)",
       "rss_mb": 4100, "max_rss_mb": 4096,
       "settle_stats": {"cut_short": True, "fell_back": False, "cut": "memory"}}


class MemoryCut(unittest.TestCase):
    def test_a_memory_cut_is_named(self):
        self.assertEqual(realsite_board.capture_cut(CUT), "memory")
        self.assertIsNone(realsite_board.capture_cut({"status": "ok"}))
        self.assertIsNone(realsite_board.capture_cut(None))

    def test_the_board_lists_it_with_the_cut_sites(self):
        rows = [{"id": "wordpress", "rustkit": CUT}, {"id": "abc", "rustkit": {"status": "ok"}}]
        self.assertEqual(realsite_board.capture_cuts(rows), {"wordpress": "memory"})
        self.assertEqual(realsite_board.settle_cut_short(rows), ["wordpress"])

    def test_loads_says_why(self):
        loads, why, frac = realsite_board.rustkit_loads(CUT, None, Path("/nonexistent.ppm"))
        self.assertFalse(loads)
        self.assertTrue(why.startswith("cut: memory"), why)
        self.assertIsNone(frac)


if __name__ == "__main__":
    unittest.main()
