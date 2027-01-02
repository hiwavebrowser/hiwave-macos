#!/usr/bin/env python3
"""An id that one of the app's own pages writes into markup goes through escapeHtml() or Number().

Every `data-id="${...}"` and `data-...-id="${...}"` in crates/hiwave-app/src/ui. A selector (`[data-id="${...}"]`) is not markup.
Runs in CI's script guards and the gate's scripts stage (pytest scripts/tests), or: python3 <this file>.
"""
import re
import unittest
from pathlib import Path

PAGES = Path(__file__).resolve().parents[2] / "crates" / "hiwave-app" / "src" / "ui"
ID = re.compile(r'(?<!\[)\bdata-(?:[a-z]+-)?id="\$\{(.*?)\}"')


class AppPageIds(unittest.TestCase):
    def test_every_id_in_markup_is_escaped(self):
        found = [(page.name, value) for page in sorted(PAGES.glob("*.html")) for value in ID.findall(page.read_text())]
        self.assertGreaterEqual(len(found), 9, "the pages write their ids in another way now: change this test too")
        bare = [f"{page}: {value}" for page, value in found if not re.fullmatch(r"(?:escapeHtml|Number)\(.*\)", value)]
        self.assertEqual(bare, [])


if __name__ == "__main__":
    unittest.main()
