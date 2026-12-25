# Code that comes from Chrome

HiWave has its own engine: the HTML and CSS parsers, layout, painting, the browser window and the new JavaScript
engine (the crates whose names start with `sg-`) are written for this project. It also uses other projects' code under their licences: Boa runs
JavaScript, tiny-skia draws canvas shapes, and many Rust crates do smaller jobs.
[THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md) covers those. Chrome 148 (Chrome for Testing 148.0.7778.216) is the
reference for right answers: we record what it does with a test page and compare.

In the places below we went further and followed the source code of Chrome or of one of its parts (Blink, V8, Skia).
This page lists each one: a translation, a close adaptation, or a table with the same contents.

How to read the tables:

- "Blink" paths are below `third_party/blink/renderer/` in Chromium. V8 and Skia paths start at the root of those
  projects. The versions compared are the ones Chrome 148.0.7778.216 is built from.
- "Licence" is the one named at the top of their file. "LGPL-2.0-or-later" is the GNU Library General Public License,
  version 2 or later. The BSD files of Chromium, V8 and Skia are BSD-3-Clause.
- "Tests" are ours. Where there is no test of that piece alone, the table says so.

## Written elsewhere, and carried by Chrome too

| What | Our file | Their file | Licence | Why we adapted it | Tests |
|---|---|---|---|---|---|
| `Math` functions: logarithms, exponentials, `tan`, inverse and hyperbolic functions, `cbrt` | `crates/sg-builtins/src/fdlibm/`: `mod.rs`, `cbrt.rs`, `exp.rs`, `hyperbolic.rs`, `inverse.rs`, `log.rs`, `rem_pio2.rs`, `tan.rs`, `tests.rs` | V8 `src/base/ieee754.cc`, from Sun's fdlibm, changed by Google | Sun's permission notice; BSD-3-Clause | The last bit of a result depends on the exact steps, and pages can see it | `tests.rs` there: Chrome's own results, bit for bit |
| `Math.sin` and `Math.cos` | `crates/sg-builtins/src/glibc/`: `mod.rs`, `s_sin.rs`, `branred.rs`, `sincostab.rs`, `tests.rs` | V8 `third_party/glibc`: `s_sin.c`, `usncs.h`, `branred.c`, `branred.h`, `sincostab.c`, `mydefs.h`, `endian.h` and a constant of `dla.h`, from glibc | LGPL-2.1-or-later | As above | `tests.rs` there: Chrome's own results, bit for bit |
| `Array.prototype.sort` and `toSorted`, new JavaScript engine | `crates/sg-builtins/src/sort.rs` | V8 `third_party/v8/builtins/array-sort.tq`, from CPython's `listobject.c` | Python Software Foundation licence | The standard leaves the order of comparisons open, and a page's compare function can see it | `array.rs`, `builtins.rs` and `reviewed.rs` in `crates/sg-engine/tests/sg_against_boa/`: Chrome's own output, order of comparisons included |
| `Array.prototype.sort`, Boa | `third_party/boa_engine/src/builtins/array/v8_timsort.rs` | The same file | Python Software Foundation licence | As above | `crates/rustkit-js/tests/sort_v8_order.rs`: Chrome's results and its order of calls |

Two sets of public data are used by HiWave and by Chrome, and we take both from their publishers, not from Chrome:
Unicode's locale data (CLDR 48) and the WHATWG list of HTML character names. Section 2 of THIRD_PARTY_NOTICES.md has them.

## From Chrome's own code: JavaScript

| What | Our file | Their file | Licence | Why we adapted it | Tests |
|---|---|---|---|---|---|
| `Math.hypot` | `crates/sg-builtins/src/fdlibm/hypot.rs` | V8 `src/builtins/math.tq` | BSD-3-Clause | The last bit depends on the exact steps | `tests.rs` there: Chrome's own results, bit for bit |
| Typed array sort with a compare function | `third_party/boa_engine/src/builtins/array/v8_timsort.rs` | V8 `src/builtins/typed-array-sort.tq` | BSD-3-Clause | A page can see the order of comparisons | `crates/rustkit-js/tests/sort_v8_order.rs`: Chrome's results and its order of calls |
| Reading dates such as `March 10, 2024` | `third_party/boa_engine/src/builtins/date/formats.rs` | V8 `src/date/dateparser-inl.h`, `dateparser.h`, `dateparser.cc` | BSD-3-Clause | The standard leaves these formats to each browser, and pages rely on them | `crates/rustkit-js/tests/date_parse_formats.rs`: Chrome's answers |
| `parseInt` of long numbers in bases such as 3, 20 or 36 | `third_party/boa_engine/src/builtins/number/globals.rs`; `crates/sg-builtins/src/number/radix.rs` (`from_digits`) | V8 `src/numbers/conversions.cc` | BSD-3-Clause | The standard allows an approximate answer in these bases, and pages see Chrome's | `crates/rustkit-js/tests/parse_int_precision.rs`; `crates/sg-engine/tests/sg_against_boa/global.rs` and `number.rs`: Chrome's answers |
| `Number.prototype.toString` with a radix | `third_party/boa_engine/src/builtins/number/mod.rs`; `crates/sg-builtins/src/number/radix.rs` (`to_text`) | V8 `src/numbers/conversions.cc` | BSD-3-Clause | In Boa, not our choice: its authors adapted it. In `sg-builtins`: the standard leaves the digits of a fraction open, pages see Chrome's, and exact arithmetic gives others | Boa's: none of this piece alone. Ours: `crates/sg-engine/tests/sg_against_boa/number.rs`, Chrome's answers |

## From Chrome's own code: pages, text and drawing

| What | Our file | Their file | Licence | Why we adapted it | Tests |
|---|---|---|---|---|---|
| SVG arcs as Bezier curves | `crates/rustkit-bindings/src/svg_geometry.rs` | Blink `core/svg/svg_path_parser.cc` | LGPL-2.0-or-later | `getBBox()` and `getTotalLength()` show which curves were used | In the same file: Chrome's lengths, to two decimals |
| Length of an SVG `path`: the method of halving each curve | The same file | Blink `platform/graphics/path_traversal_state.cc` | LGPL-2.0-or-later | `getTotalLength()` shows the method | As above |
| Length of the other SVG shapes | The same file | Skia `src/core/SkContourMeasure.cpp` | BSD-3-Clause | Chrome adds up straight pieces: a circle of radius 10 is 62.43 long, not 62.83 | As above |
| Darkness of text on macOS: smoothing test, contrast table, choice of glyph mask | `crates/rustkit-renderer/src/glyph.rs`, `crates/rustkit-text/src/macos.rs` | Skia `src/core/SkMaskGamma.cpp`, `src/core/SkPaintPriv.cpp`, `src/ports/SkTypeface_mac_ct.cpp`, `src/ports/SkScalerContext_mac_ct.cpp`, `src/utils/mac/SkCTFont.cpp` | BSD-3-Clause | Text was thinner and paler than Chrome's on every page | `crates/rustkit-engine/src/tests/text_coverage_tests.rs`: the ink in a line of text, within 4% of Chrome's |
| Taller lines for Times, Helvetica and Courier on macOS | `crates/rustkit-text/src/macos.rs` | Blink `platform/fonts/font_metrics.cc` | BSD-3-Clause | Every line of text in these fonts depends on this one rule | None of this piece alone |
| Fonts to try for symbols on Windows, by Unicode block | `crates/rustkit-text/src/win.rs` | Blink `platform/fonts/win/font_fallback_win.cc` | BSD-3-Clause | Windows itself picks another font than Chrome does | None of this piece alone |
| Two rows of the `font-size` keyword table, and the change of size with `monospace` | `crates/rustkit-css/src/lib.rs` | Blink `core/css/font_size_functions.cc`, `core/css/resolver/font_builder.cc` | LGPL-2.0-or-later | The standard does not fix these sizes | `crates/rustkit-engine/src/tests/monospace_size_tests.rs`, `crates/rustkit-css/src/monospace_size_unit_tests.rs` |
| Width of a text field, with the list of 34 fonts whose average width is not used | `crates/rustkit-layout/src/replaced_forms.rs` | Blink `core/layout/forms/layout_text_control.cc`, `core/layout/layout_box.cc`, `platform/fonts/simple_font_data.cc` | LGPL-2.0-or-later; BSD-3-Clause for the last | No standard gives this width, and the list cannot be worked out from a rule | `crates/rustkit-engine/src/tests/set5_input_content_width_tests.rs`: Chrome's widths |
| Lengths and gaps of dashed borders | `crates/rustkit-layout/src/paint/border_outline.rs` | Blink `platform/graphics/styled_stroke_data.cc` | BSD-3-Clause | The standard leaves the spacing open | `crates/rustkit-layout/src/hit_stack_tests.rs` |
| Size and place of list bullets and triangles | `crates/rustkit-layout/src/marker.rs` | Blink `core/layout/list/list_marker.cc`, `core/paint/text_fragment_painter.cc` | BSD-3-Clause | The standard leaves both open | `crates/rustkit-engine/src/tests/css_lists_tests.rs` |
| Length and position of a scrollbar's thumb | `crates/rustkit-layout/src/scroll.rs` | `cc/input/scroll_utils.cc` in Chromium; Blink `core/scroll/scrollbar_theme.cc` | BSD-3-Clause; BSD-2-Clause | The rounding decides which pixels are drawn | `crates/rustkit-engine/src/tests/styled_scrollbar_tests.rs` |
| Turning canvas pixels back from premultiplied colour | `crates/rustkit-canvas/src/raster.rs` | Skia `include/core/SkUnPreMultiply.h`, `src/core/SkUnPreMultiply.cpp` | BSD-3-Clause | `getImageData()` shows the rounding | None of this piece alone |
| Older names of CSS properties, such as `-webkit-box-shadow` | `crates/rustkit-cssparser/src/property_alias.rs`, `crates/rustkit-bindings/src/dom/js/06_inline_style.js` | Blink `core/css/css_properties.json5` (the names only) | BSD-3-Clause | It is a list of names; pages use them | `crates/rustkit-engine/src/tests/css_alias_tests.rs`: Chrome's answers |

## What this page does not list

**Values and behaviour we measured.** Most of the comments in our code that name Chrome mean this. We load a page in
Chrome, write down what it does, and write our own code to give the same answer. Examples are the default sizes of
buttons and checkboxes, the order in which events arrive, the wording of JavaScript error messages, and the pixels in our
picture tests. Rules from the HTML, CSS, SVG and ECMAScript standards are not listed either, even where Chrome is what we
checked our reading against.

**Libraries that come from Google or contain its code.** tiny-skia is a Rust version of part of Skia, and the
encryption crates `aws-lc-sys` and `ring` contain code from BoringSSL. We use them unchanged, like any other library.
THIRD_PARTY_NOTICES.md has them.

## The rule for new code

We write new code ourselves unless there is a reason not to. Measuring Chrome and following the standard come first.
A change that adapts Chrome's code needs all of these, in the same change:

1. a reason that can be stated in a sentence, such as "pages can see the last bit of the result";
2. a line in a table above;
3. the notice that the licence asks for in THIRD_PARTY_NOTICES.md, and the source file and its licence named in our file:
   at its top, or beside the piece.

`scripts/tests/test_chrome_derived_code.py` checks part of this: a source file whose opening comment says it is a Rust
translation or port must be named here, and every file of ours named here must exist. It cannot find an adaptation that
does not say so.
