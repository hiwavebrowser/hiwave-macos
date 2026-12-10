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
rule's paint-only bit (`rule_paints_only`, `same_rules`).

## The read (bindings)

`write_reach` for a `class` write on an HTML element: if every class the write adds or removes
is paint only (`DomHost::paint_classes`, installed by `publish_geometry` from the live index) and
the document has no shadow roots, the write is `Reach::Paint(LAYER_PAINT)`, as an inline
colour write already is (TREE-REUSE step 2). Offset, client and rect reads answer from the
published layout; `getComputedStyle` still builds.

## The frame (engine)

`DirtySet::attribute`: such a class is applied with `apply_declared`. It marks the element (and
the later siblings for `+`/`~`) `STYLE | PAINT | PAINT_DECLARED`, plus `SUBTREE_STYLE` for an
ancestor-position class. The root element and body are not turned into `root_or_body`.

`script_restyle_roots` accepts `SUBTREE_STYLE` on a `PAINT_DECLARED` node and reports whether
every root is declared. `repaint_script_restyled` then:

- with a kept tree and no root/body root: the existing LPF1 path (build the written subtrees,
  compare with the kept tree, copy paint);
- with no kept tree, a forced read's tree, or the root element or body written:
  `repaint_declared_paint` builds the whole page (no layout), checks `same_shape` against the laid
  tree, copies every box's paint (`copy_all_paint`), paints, and keeps the build as the next
  write's kept tree. It refuses while animations run.

## Cost and what is left

Toggle phase, both elements pages, 2 runs each, base/fix interleaved (load 15-18): forced
807-864 ms + frame 94-111 ms -> no forced layout + frame 328-337 ms (build ~255, layout skipped).
The rest is one full style build. A descendant invalidation set (restyle only the elements a
`.c2x-alt .zN` subject can match, ~10%) is the follow-up.

## Not covered

- Classes in shadow trees, `:has()` arguments, or under `[class]` selectors keep the old path.
- `opacity`, `transform`, `visibility`, `fill`/`stroke` are not in the declared list.
