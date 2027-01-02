#!/usr/bin/env python3
"""The scripts the app adds to web pages build their elements with createElement() and textContent, never from markup.

Every .js file in crates/hiwave-app/src/ui except the chart library, which only the app's report page loads.
Runs in CI's script guards and the gate's scripts stage (pytest scripts/tests), or: python3 <this file>.
"""
import re
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parents[2] / "crates" / "hiwave-app" / "src" / "ui"
LIBRARIES = {"chart.umd.min.js"}
MARKUP = re.compile(r"\b(?:innerHTML|outerHTML|insertAdjacentHTML|createContextualFragment|setHTMLUnsafe|parseFromString|srcdoc)\b|\bdocument\.write")


class PageScripts(unittest.TestCase):
    def test_no_markup_is_written(self):
        scripts = [f for f in sorted(SCRIPTS.glob("*.js")) if f.name not in LIBRARIES]
        self.assertIn("context_menu.js", [f.name for f in scripts])
        found = [f"{f.name}:{n}: {line.strip()[:80]}" for f in scripts for n, line in enumerate(f.read_text().splitlines(), 1) if MARKUP.search(line)]
        self.assertEqual(found, [])


if __name__ == "__main__":
    unittest.main()
