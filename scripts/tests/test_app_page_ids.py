#!/usr/bin/env python3
"""An id or a value that the app's own pages and scripts write into markup goes through escapeHtml(), encodeURIComponent()
or Number().

It looks at `id`, `data-...-id`, `value` and `for` in crates/hiwave-app/src/ui (.html and .js, without the chart library):
`data-id="${...}"`, with either quote and with text around the value, and `'data-id="' + ... + '"'`. A selector
(`[data-id="${...}"]`) is not markup.
Runs in CI's script guards and the gate's scripts stage (pytest scripts/tests), or: python3 <this file>.
"""
import re
import unittest
from pathlib import Path

PAGES = Path(__file__).resolve().parents[2] / "crates" / "hiwave-app" / "src" / "ui"
LIBRARIES = {"chart.umd.min.js"}
NAME = r"(?<![\[\w.-])(?:data-(?:[a-z]+-)*id|id|value|for)="
IN_TEXT = re.compile(NAME + r"""\\?(["'])((?:(?!\1).)*?\$\{(?:(?!\1).)*)\1""")
ADDED = re.compile(NAME + r"""\\?["'][^"'`<>]*["'`]\s*\+\s*([^+;]+)""")
SAFE = re.compile(r"(?:escapeHtml|encodeURIComponent|Number)\(.*\)")


def written(text):
    """The expressions that `text` writes into those attributes."""
    found = [value for _, whole in IN_TEXT.findall(text) for value in re.findall(r"\$\{(.*?)\}", whole)]
    return found + [value.strip() for value in ADDED.findall(text)]


def bare(text):
    return [value for value in written(text) if not SAFE.fullmatch(value)]


class AppPageIds(unittest.TestCase):
    def test_every_id_in_markup_is_escaped(self):
        files = [f for f in sorted(PAGES.iterdir()) if f.suffix in (".html", ".js") and f.name not in LIBRARIES]
        texts = {f.name: f.read_text() for f in files}
        self.assertGreaterEqual(sum(len(written(t)) for t in texts.values()), 12, "the pages write their ids in another way now: change this test too")
        self.assertEqual([f"{name}: {value}" for name, text in texts.items() for value in bare(text)], [])

    def test_what_it_finds(self):
        for text, value in [
            ('<a data-id="${item.id}">', "item.id"), ("<a data-id='${item.id}'>", "item.id"), ('<a id="row-${n}-${escapeHtml(x)}">', "n"),
            ('<input value="${cred.url}">', "cred.url"), ("'<a data-tab-id=\"' + tab.id + '\">'", "tab.id"), ('"<a id=\\"" + x + "\\">"', "x"),
        ]:
            self.assertEqual(bare(text), [value], text)
        for text in ['<a data-id="${escapeHtml(item.id)}">', "'<a id=\"' + Number(n) + '\">'", '`.tab[data-tab-id="${tab.id}"]`', '<a id="fixed">', "el.value = '' + x"]:
            self.assertEqual(bare(text), [], text)


if __name__ == "__main__":
    unittest.main()
