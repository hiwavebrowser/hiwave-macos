#!/usr/bin/env python3
"""STYLE-IN: the CSS properties the bindings call parsed are exactly the ones the engine parses.

`PARSED_CSS` (crates/rustkit-bindings/src/dom/js/06_inline_style.js) answers `'transform' in el.style`
and CSS.supports' property check. A page's feature test reads it, so a name on it the engine drops would
be a faked API, and a parsed property missing from it makes libraries take their no-support path (GSAP
found no transform property on github.com, and every tween threw).

"Parsed" is what the CSS census means by it (trench/devtools/tools/css_census, `extract_arms`): an arm in
`apply_style_property(_with_weight)` or `logical_to_physical`, including the names a `_ if f(property)`
guard arm accepts, kept to the names the pinned Chromium has as CSS properties (value keywords such as
`inherit` are arms too). Chromium's names are in tools/parity_oracle/style_in_cases.json
(style_in_log.mjs --write).

Standard library only (script-guards lane). Run: python3 scripts/tests/test_css_parsed_properties.py
"""
import json
import re
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
INLINE_JS = REPO / "crates/rustkit-bindings/src/dom/js/06_inline_style.js"
CASES = REPO / "tools/parity_oracle/style_in_cases.json"
SIGNATURES = ("fn apply_style_property(", "fn apply_style_property_with_weight(", "fn logical_to_physical(")


def sources(crate):
    return "\n".join(p.read_text() for p in sorted((REPO / "crates" / crate / "src").rglob("*.rs")))


def fn_body(src, signature):
    at = src.find(signature)
    if at < 0:
        return None
    start, depth = src.find("{", at), 0
    for i in range(start, len(src)):
        if src[i] == "{":
            depth += 1
        elif src[i] == "}":
            depth -= 1
            if depth == 0:
                return src[start:i]
    return None


def read_heads(body, guards, names):
    """The `"a" | "b" =>` heads of one match at its own indentation (8 to 12 columns), as the census reads them."""
    lines = body.split("\n")
    for i, line in enumerate(lines):
        indent, first = len(line) - len(line.lstrip()), line.strip()
        if not 8 <= indent <= 12:
            continue
        if first.startswith("_ if "):
            if "=>" in first:
                guards.append(first.split("=>")[0])
            continue
        if not first.startswith('"'):
            continue
        head, nxt = first, i + 1
        while "=>" not in head and nxt < len(lines):
            more = lines[nxt].strip()
            if not head.endswith("|") and not more.startswith("|"):
                break
            head, nxt = head + " " + more, nxt + 1
        if "=>" not in head:
            continue
        for part in head.split("=>")[0].split(" if ")[0].split("|"):
            name = part.strip().strip('"')
            if name and re.fullmatch(r"[A-Za-z-]+", name):
                names.add(name.lower())


def engine_arms():
    src, helpers = sources("rustkit-engine"), sources("rustkit-css")
    arms, unread = set(), []
    for signature in SIGNATURES:
        body = fn_body(src, signature)
        if body is None:
            unread.append(signature)
            continue
        guards = []
        read_heads(body, guards, arms)
        for cond in guards:
            m = re.search(r"([\w:]+)\(property", cond)
            gbody = m and (fn_body(helpers, "fn %s(" % m.group(1).split("::")[-1])
                           or fn_body(src, "fn %s(" % m.group(1).split("::")[-1]))
            names = set()
            if gbody:
                read_heads(gbody, [], names)
                prefix = re.search(r'strip_prefix\("([^"]+)"\)', gbody)
                if prefix:
                    names |= {prefix.group(1) + n for n in names}
            if not names:
                unread.append(cond)
            arms |= names
    return arms, unread


def listed():
    text = INLINE_JS.read_text()
    block = re.search(r"var PARSED_CSS = objCreate\(null\);\s*\(([\s\S]*?)\)\.split\(' '\)", text)
    assert block, "PARSED_CSS not found in %s" % INLINE_JS
    return set(" ".join(re.findall(r"'([^']*)'", block.group(1))).split())


class ParsedProperties(unittest.TestCase):
    def test_the_list_is_the_engines_parsed_chromium_properties(self):
        chrome = set(json.loads(CASES.read_text()).get("chrome_css_properties") or [])
        self.assertGreater(len(chrome), 300, "record Chromium's names: node tools/parity_oracle/style_in_log.mjs --write")
        arms, unread = engine_arms()
        self.assertEqual(unread, [], "arms the reader cannot follow hide parsed properties")
        self.assertIn("transform", arms)
        want, have = arms & chrome, listed()
        self.assertEqual(sorted(have - want), [], "listed but not parsed (or not a Chromium property): a faked API")
        self.assertEqual(sorted(want - have), [], "parsed but not listed: pages are told the engine lacks them")


if __name__ == "__main__":
    unittest.main()
