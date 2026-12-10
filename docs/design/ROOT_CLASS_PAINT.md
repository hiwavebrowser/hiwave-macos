# C2X-ROOT-CLASS-PAINT: class writes that switch only colours

Row: C2X-ROOT-CLASS-PAINT (PLAN-z). Measurements: `docs/diagnostics/2026-12-09/root_class_paint/`.

## Problem

Census2x's elements pages (31.6k elements) have a toggle phase: script adds a class to `<html>`
whose rules (`.c2x-alt .zN`) set `color` only, then reads `offsetHeight`. Chrome 148 takes 46 ms.
On develop:

- the read forces a full build and layout (`class:offset`, ~810-860 ms at load 15-18);
- the frame relayout then goes `full_reason=root_or_body`, `script_restyle=refused:full`
  (it reuses the forced tree, ~100 ms).

Nothing in the write can move a box: every rule the class switches sets a colour.

## What decides "paint only"

`InvalidationIndex::note_rule(selector, properties)` (called for every rule by
`index_sheet`) records, per class, whether any rule naming it declares a property outside
`PAINT_DECLARATIONS` (color, background-color, the border/outline/text-decoration/caret
colours; not opacity, transform or custom properties). Such classes go into `layout_classes`.
`note_selector` alone (no declarations) counts as not paint.

`paint_only_class(name)` is true when the class is not in `layout_classes`, no selector reads the
`class` attribute (`[class*=x]` can match any name), and the class is placed (not `ANYWHERE`, not
`IN_HAS`). A class no rule names is paint only (it changes nothing).

The rule index is reused while its selectors are the same (`shared_rule_index`, the per-sheet
parts). A CSSOM declaration edit keeps the selector, so both reuse keys now also compare each
rule's note (`rule_note`, `same_rules`): its paint-only bit and its `attr(class)` bit.

A declaration that reads the class attribute (`content: attr(class)`, or a custom property holding
it) is filed as a `[class]` selector on the rule's subject (and its subtree, for a custom
property): any class write restyles that element, and no class is paint only (#1825 R2).

## The read (bindings)

`write_reach` for a `class` write on an HTML element: if every class the write adds or removes
is paint only (`DomHost::paint_classes`, installed by `publish_geometry` from the live index) and
the document has no shadow roots, the write is `Reach::Paint(LAYER_PAINT)`, as an inline
colour write already is (TREE-REUSE step 2). Offset, client and rect reads answer from the
published layout; `getComputedStyle` still builds.

## The frame (engine)

`DirtySet::attribute`: a class write is paint only when every class it adds or removes is (the
union, #1825 R2: `className = 'alt wide'` with a width on `.wide` is a layout write as a whole).
Its classes are then applied with `apply_declared`. It marks the element (and
the later siblings for `+`/`~`) `STYLE | PAINT | PAINT_DECLARED`, plus `SUBTREE_STYLE` for an
ancestor-position class. The root element and body are not turned into `root_or_body`.

Every other mark (`DirtySet::mark`) also files its node in `DirtySet::undeclared`. A node there is
not a declared node whatever its bits: some write since the last layout may have changed its
geometry (#1825 R2). The set is the whole task's log, forced reads included, so "every root is
declared" means every change since the last relayout was paint only.

`script_restyle_roots` accepts `SUBTREE_STYLE` on a `PAINT_DECLARED` node that is not in
`undeclared` and reports whether every root is declared. `repaint_script_restyled` then:

- with no root element or body written: the existing LPF1 path (build the written subtrees,
  compare with the kept tree, copy paint), or a full layout without a kept tree;
- with the root element or body written and the published layout's kept tree:
  `repaint_declared_paint` builds the whole page (no layout), compares every box with the kept
  tree as LPF1 does (`script_restyle_needs_layout`: the boxes, and every style differing in paint
  only; #1825 R1), checks `same_shape` against the laid tree, copies every box's paint
  (`copy_all_paint`), paints, and keeps the build as the next write's kept tree. It refuses
  while animations run, and with no kept tree or a forced read's.

So the whole-page path needs a kept tree. The first such write in a document lays out, and its
build is kept (`want_script_unlaid`) for the next one; later writes take the paint path. (An
earlier head kept a tree from the load on for every page with a paint-only ancestor class; that
is a second box tree on most board sites, so it was dropped, #1825 R2 note.)

## Cost and what is left

Toggle phase, both elements pages, 2 runs each, base/fix interleaved (load 15-18): forced
807-864 ms + frame 94-111 ms -> no forced layout + frame 328-337 ms (build ~255, layout skipped).
The rest is one full style build. After #1825 R1/R2 the frame also compares every box with the
kept tree: toggle frame 440-530 ms (build ~260-310, layout skipped), develop forced 910-1074 ms +
frame 103-143 ms in the same runs (load 10-25, `ab_r1r2.jsonl`). A descendant invalidation set (restyle only the elements a
`.c2x-alt .zN` subject can match, ~10%) is the follow-up.

## Not covered

- Classes in shadow trees, `:has()` arguments, or under `[class]` selectors keep the old path.
- `opacity`, `transform`, `visibility`, `fill`/`stroke` are not in the declared list.
