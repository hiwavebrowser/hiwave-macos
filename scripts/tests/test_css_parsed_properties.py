#!/usr/bin/env python3
"""STYLE-IN: the CSS properties the bindings call parsed are exactly the ones the engine parses.

`PARSED_CSS` (crates/rustkit-bindings/src/dom/js/06_inline_style.js) answers `'transform' in el.style`
and CSS.supports' property check. A page's feature test reads it, so a name on it the engine drops would
be a faked API, and a parsed property missing from it makes libraries take their no-support path (GSAP
found no transform property on github.com, and every tween threw).

"Parsed" is what the CSS census means by it (trench/devtools/tools/css_census, `extract_arms`): an arm in
`apply_style_property(_with_weight)` or `logical_to_physical`, including the names a guard arm
(`_ if f(property)`, `property if f(property)`) accepts, plus the SVG paint properties (`SVG_PAINT_PROPERTIES`, drawn by svg_layout.rs), kept to the names the pinned Chromium has as CSS properties (value keywords such as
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
# Parsed but not drawn (no layout or paint reads the value past a stacking-context bit or a flag):
# claiming them would send a site down a path it then cannot see. Each leaves when the engine draws it.
NOT_DRAWN = {
    "mask-mode", "mask-composite", "-webkit-mask-mode", "-webkit-mask-composite",  # accepted, not modelled
    # Masks paint only a background colour through a url() image (paint/background.rs): no gradients,
    # text, borders or descendants, so a site's mask would not show.
    "mask", "mask-image", "mask-size", "mask-position", "mask-repeat", "mask-origin", "mask-clip",
    "-webkit-mask", "-webkit-mask-image", "-webkit-mask-size", "-webkit-mask-position",
    "-webkit-mask-repeat", "-webkit-mask-origin", "-webkit-mask-clip",
    "contain",  # only whether the box holds fixed descendants; no size, layout or paint containment
    "perspective", "transform-style",  # a stacking context only; no 3D
    "mix-blend-mode",  # a stacking context only; no blending
    "content-visibility", "view-transition-name",  # a stacking context only
    "writing-mode", "-webkit-writing-mode",  # a flag only; no vertical text
    "columns", "column-width",  # a flag only; no multi-column layout
}
# CSS.supports' hand list before STYLE-IN (develop 21eb4b104). None may turn false: a site that saw yes
# and drew with it would switch to its fallback. (column-count is on it and only sets a flag: CSS audit.)
SUPPORTED_BEFORE = set("""
    -webkit-background-clip -webkit-text-fill-color align-content align-items align-self animation
    animation-delay animation-direction animation-duration animation-fill-mode animation-iteration-count
    animation-name animation-play-state animation-timing-function aspect-ratio background
    background-clip background-color background-image background-origin background-position
    background-repeat background-size block-size border border-block border-block-color border-block-end
    border-block-end-color border-block-end-style border-block-end-width border-block-start
    border-block-start-color border-block-start-style border-block-start-width border-block-style
    border-block-width border-bottom border-bottom-color border-bottom-left-radius
    border-bottom-right-radius border-bottom-style border-bottom-width border-color
    border-end-end-radius border-end-start-radius border-inline border-inline-color border-inline-end
    border-inline-end-color border-inline-end-style border-inline-end-width border-inline-start
    border-inline-start-color border-inline-start-style border-inline-start-width border-inline-style
    border-inline-width border-left border-left-color border-left-style border-left-width border-radius
    border-right border-right-color border-right-style border-right-width border-start-end-radius
    border-start-start-radius border-style border-top border-top-color border-top-left-radius
    border-top-right-radius border-top-style border-top-width border-width bottom box-shadow box-sizing
    clear color column-count column-gap content display flex flex-basis flex-direction flex-grow
    flex-shrink flex-wrap float font font-family font-size font-style font-weight gap grid-area
    grid-auto-columns grid-auto-flow grid-auto-rows grid-column grid-column-end grid-column-start
    grid-gap grid-row grid-row-end grid-row-start grid-template grid-template-areas
    grid-template-columns grid-template-rows height inline-size inset inset-block inset-block-end
    inset-block-start inset-inline inset-inline-end inset-inline-start justify-content justify-items
    justify-self left letter-spacing line-break line-height margin margin-block margin-block-end
    margin-block-start margin-bottom margin-inline margin-inline-end margin-inline-start margin-left
    margin-right margin-top max-block-size max-height max-inline-size max-width min-block-size
    min-height min-inline-size min-width object-fit opacity order overflow overflow-wrap overflow-x
    overflow-y padding padding-block padding-block-end padding-block-start padding-bottom padding-inline
    padding-inline-end padding-inline-start padding-left padding-right padding-top position right rotate
    row-gap scale text-align text-decoration text-decoration-color text-decoration-line
    text-decoration-style text-overflow text-transform top transform transform-origin transition
    transition-delay transition-duration transition-property transition-timing-function translate
    vertical-align visibility white-space width word-break word-spacing word-wrap z-index
""".split())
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
        if first.startswith(("_ if ", "property if ")):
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
                for listed in re.findall(r'matches!\(\s*\w+,([\s"|A-Za-z-]*)\)', gbody):
                    names |= set(re.findall(r'"([A-Za-z-]+)"', listed))
                prefix = re.search(r'strip_prefix\("([^"]+)"\)', gbody)
                if prefix:
                    names |= {prefix.group(1) + n for n in names}
            if not names:
                unread.append(cond)
            arms |= names
    return arms, unread


def svg_paint():
    """The SVG paint properties an author sheet may set; svg_layout.rs draws them from CSS."""
    src = (REPO / "crates/rustkit-engine/src/lib.rs").read_text()
    block = re.search(r"const SVG_PAINT_PROPERTIES: &\[&str\] = &\[([^\]]*)\]", src)
    assert block, "SVG_PAINT_PROPERTIES not found"
    return set(re.findall(r'"([a-z-]+)"', block.group(1)))


def listed():
    text = INLINE_JS.read_text()
    block = re.search(r"var PARSED_LIST =\s*([\s\S]*?);\n", text)
    assert block, "PARSED_LIST not found in %s" % INLINE_JS
    return set(" ".join(re.findall(r"'([^']*)'", block.group(1))).split())


class ParsedProperties(unittest.TestCase):
    def test_the_list_is_the_engines_parsed_chromium_properties(self):
        chrome = set(json.loads(CASES.read_text()).get("chrome_css_properties") or [])
        self.assertGreater(len(chrome), 300, "record Chromium's names: node tools/parity_oracle/style_in_log.mjs --write")
        arms, unread = engine_arms()
        self.assertEqual(unread, [], "arms the reader cannot follow hide parsed properties")
        self.assertIn("transform", arms)
        self.assertIn("fill", svg_paint())
        want, have = ((arms | svg_paint()) & chrome) - NOT_DRAWN, listed()
        self.assertEqual(sorted(have - want), [], "listed but not parsed (or not a Chromium property): a faked API")
        self.assertEqual(sorted(want - have), [], "parsed but not listed: pages are told the engine lacks them")

    def test_nothing_css_supports_said_yes_to_turns_no(self):
        self.assertEqual(len(SUPPORTED_BEFORE), 196)
        self.assertEqual(sorted(SUPPORTED_BEFORE - listed()), [])


if __name__ == "__main__":
    unittest.main()
