# SHEET-ADD-SCOPED-RESTYLE: a late stylesheet without a full build

Status: design, not built. Row SHEET-ADD-SCOPED-RESTYLE (trench/z/PLAN-z.md).

## The problem, measured

YouTube's watch page gets three `<link>` sheets after the load. Each one runs `relayout cause=stylesheet_loaded`
as a full build, logged `full_reason=no_dom_record`.

The measurement:
- **Setup:** develop c66b04620 with a scratch timing patch, `parity-capture` release, the board's YouTube HAR on
  replay (`--time-scale 0`), MacBook, `RUSTKIT_RETAINED_STYLES=off`.
- **Prep columns:** these are the build's sheet preparation, which `extract_ms` covers.
- **`rule_index`:** `shared_rule_index`, rebuilt because the sheet fingerprint changed.

| Sheet | Rules | Style rules that apply at 1280x800 | Elements a rule could match (of all) | Build ms | of which `rule_index` | copy + `@media` + layers + vars + flags |
|---|---|---|---|---|---|---|
| 1 | 36 | 0 (36 `@font-face`) | 0 of 1379 | 188.8 | 160.1 | 9.6 |
| 2 | 6 | 0 (6 `@font-face`) | 0 of 1379 | 194.1 | 163.4 | 10.5 |
| 3 | 3495 | 3448: 3422 keyed, 26 universal subjects; 62 `@keyframes` | 832 of 1591 (376 `path`, 346 `div`) | 230.1 | 194.8 | 11.3 |

Two findings change the row's premise.

1. **The restyle is not the cost.** About 85% of each build is rebuilding the rule index from scratch, about 8 µs per
   rule over 19-23k rules. The cascade walk itself is about 15 ms, as in an ordinary build on this page. A scoped
   restyle alone saves at most that 15 ms.
2. **The 36- and 6-rule sheets contain no style rule.** They only register web fonts. No element's computed style
   can change, so the right restyle for them is none.

## Design: three parts, in this order

### A. A rule index per sheet, merged (every fingerprint change gets cheaper)

- **Today:** `build_rule_index` walks every rule of every sheet. For each rule it computes `subject_keys`,
  specificity, the prepared selector, pseudo keys and `SelectorReads`, and files the rule in buckets by global
  index `g`, which is document order.
- **Change:** build a `RuleIndexPart` per sheet: that work, numbered from 0 within the sheet.
  - Cache parts by sheet identity: the `Rc<Stylesheet>` of a `<link>`, the sheet-cache entry of a `<style>`.
    An adopted sheet and `@property` text are cached by their text.
  - The view's index becomes a merge of its sheets' parts in document order. Each part's numbers are offset by
    the rules before it, and its buckets and reads are appended.
- **Where a late sheet sits:** a late `<link>` can sit anywhere in document order (link order). The merge renumbers
  the sheets after it, so a mid-order insert costs the same as an append.
- **Cost:** the merge copies `Rc`s and offsets numbers, O(total rules). The new sheet's part is O(its rules).
- **Expected** (pro rata at the measured 8.3 µs per rule, merge cost to be measured):
  - sheets 1 and 2: index from about 160 ms to the merge (a few ms);
  - sheet 3: about 195 ms to about 30 ms plus the merge.
- **Wider effect:** this also helps every other fingerprint change: an edited `<style>`, an adopted sheet, a new
  `<link>`.

> **Known costs (from the #1793 R1):** (1) the parts are held beside the merged index, bounded by 60k rules;
> a large site's parts stay on the thread until a later build crosses the bound (YouTube peak RSS showed no change
> outside run-to-run spread). (2) A CSS-in-JS sheet grown one `insertRule` at a time (emotion, styled-components)
> adds a part per step, each the size of the sheet so far, until the sweep; each step re-indexes that one sheet,
> where develop re-indexed every sheet.

### B. A sheet with no style rule restyles nothing

- **Condition:** every rule of the added sheets is `@font-face`, or a style rule that does not apply at the viewport
  (`Rule::applies_at`, the link's `media` included), and the sheets bring:
  - no `@keyframes`;
  - no layer statement;
  - no `@property`;
  - no `@container` rule or container-query unit.
- **Then:**
  - The prepared sheets and the index take the new sheet, through A.
  - The box tree is kept as built and only laid out again: no restyle, no box build.
- **`@font-face` itself:**
  - `load_local_web_fonts` still registers the faces.
  - A face that changes shaping reaches layout through the existing `FontLoaded` path; no computed style changes.
  - Every kept box must already carry the family its style names, as today.
- **The bar:** this is what meets it for sheets 1 and 2: no restyle, and a frame identical to a full build.

### C. A sheet with style rules restyles the elements its rules can match

> **Status (2026-12-09): not built.** The count from the 31 board HARs (8 s replay, develop e00456b7e with a
> scratch classifier) is below. Of 15 late sheets on 8 sites, B takes 2 (YouTube) and C would apply to 4: baidu 1,
> bing 2 and cargurus 1. Two of those 4 match no element at all, so C would restyle a subset on just 2 sheets
> (baidu 139 of 543 candidate elements, bing 23 of 564). The other 9 stay full for these reasons (a sheet can
> have several): `@keyframes` 7, a universal subject 5, an `html`/`body` candidate 5, candidates over half the
> page 4, `@container` 1. That is too little to pay for the splice risk, so the coordinator closed C. The design
> below is kept for if the count changes.

- **Restyle roots:** for each added rule that applies, take its subject keys (`LayoutCtx::subject_keys`: id, class,
  tag, attribute). The elements that `Engine::keys_may_match` accepts become restyle roots.
  - Matching a rule's subject keys is necessary for matching the rule, so no other element's matched rules change.
  - A root's whole subtree is built again (`spliced_build`). That covers inheritance, custom properties read with
    `var()`, `::before`/`::after`, and a `:has()` subject (its compound is the subject).
- **The splice:** the roots go to `spliced_build` as the written set, through `restyle_plan`. The retained-styles
  splice (#1791) rebuilds those roots and keeps every other box. Cluster A's drawing-ancestor rule applies: a match
  on a `path` rebuilds its `<svg>`.
- **Full, as today, when any of these holds:**
  - a subject with no key: `*`, `:root`, `:not(...)` alone, `::selection`, or anything `subject_keys` returns as
    universal. Sheet 3's 26 such rules (`.iv-drawer-content *`) make it full in this version. A later step can take
    the subtree of each element that matches the ancestor compound.
  - a candidate that is `html` or `body` (the `root_or_body` rule, `:root` custom properties included);
  - candidates above half of the document's elements: a full walk is no slower;
  - the link list lost or reordered a link: only additions are scoped;
  - `@property`, which changes the registry for every element;
  - `@container` rules or container-query units, on a page that had none: the container walk switches on;
  - a layer statement, or a layered rule that names a layer already declared: layer order can change;
  - `@keyframes` whose name appears in any element's computed `animation-name`. This version is full whenever the
    added sheets bring `@keyframes`. A later version can add those elements as roots.
- **`@media` and `@import`:**
  - `@media` (and the link's `media`) is decided at the viewport, as `keep_rules_for_viewport` does. A rule that does
    not apply now is in the prepared sheets for a later resize, which builds in full anyway.
  - `@import` is skipped by the parser and never fetched, so there is nothing to do. When imports are fetched, an
    imported sheet arrives as part of its parent and is classified with it.
- **Shadow trees:** document sheets match document-tree elements only (`shadow_tree`: each tree has its own sheets).
  - A shadow tree's elements change only by inheritance from their host, and a host that is a root has its shadow
    tree rebuilt with its subtree.
  - Shadow sheets (`<style>` inside the tree) do not come through this path.
  - `::part` and `::slotted` in a document sheet are full in this version.
- **`adoptedStyleSheets`:** they change the fingerprint by their text and are not sheet arrivals. They stay full in
  this version. The same delta-and-classify step applies to an appended adopted sheet later.
- **Where it plugs in:**
  - `relayout` refuses the script path for a `stylesheet_loaded` cause (`script_restyle=refused:cause`). The sheet
    arrival in the live loop instead computes this dirty set and passes it with the cause, from the owners before
    and after `rebuild_link_sheets`.
  - The splice also needs a kept tree (`script_unlaid`). Keeping the tree after a build while a sheet link is still
    pending is part of this step.
  - Its refusals log `splice=miss:<why>` as today, plus `sheet_full=<why>` for the reasons above.

## Verification

- **Red tests first** (rustkit-engine headless suite, `sheet_add_tests.rs`), each comparing the scoped result with a
  full build by `first_box_difference`. Planned cases:
  - a font-face-only sheet;
  - a keyed sheet;
  - a mid-order insert;
  - a universal subject;
  - a `:root` custom property;
  - an `@keyframes` an element already names;
  - a layer statement;
  - a sheet under a `media` that does not match.
- **A verify mode:** `RUSTKIT_RETAINED_STYLES=boxes-verify` also builds in full after a scoped sheet add and logs any
  difference, as the script splice does.
- **The bar:**
  - On the YouTube replay, sheets 1 and 2 log no restyle, and the dumped frame is pixel-identical with `off`.
  - The 31-HAR `boxes-verify` sweep shows 0 differences.
  - The real-site board, off vs on, both arms.

## Expected wins on YouTube (to be measured after each part)

> **Measured (2026-12-09):** see #1793 (A) and #1796 (B). On the YouTube replay, the sum of the sheet-arrival
> relayouts per load was 679.8 ms on develop and 119.8 ms with A and B merged (median of 5, interleaved).

| Sheet | Today | After A | After A+B | After A+B+C |
|---|---|---|---|---|
| 36 rules | 205 ms | ~45 ms | under 10 ms (merge + layout) | same |
| 6 rules | 212 ms | ~50 ms | under 10 ms | same |
| 3495 rules | 262 ms | ~95 ms | ~95 ms | ~95 ms (full: universal subjects and `@keyframes`) |

About 680 ms of builds per page load becomes about 115 ms. Most of the gain is part A, which needs no splice.
Part C pays off on sites whose late sheets are keyed, but not on YouTube's third sheet. The sweep's per-sheet
classification (`SCRATCHSHEET` in the scratch patch) can count, across the 31 HARs, how often C would apply,
before C is built.
