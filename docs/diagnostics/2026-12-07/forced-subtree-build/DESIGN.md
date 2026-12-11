# FORCED-SUBTREE-BUILD: a forced build styles and builds what the writes reached

Step 2 of the order approved after the microsoft trigger map (exchange #2925). Step 1, the
shadow-scoped DirtySet, is atlas-impl2's (`restyle_invalidation.rs`); this branch rebases onto
theirs once it is pushed and does not edit `DirtySet::compute`.

## The measurement

microsoft at the board's 5 s budget (slotchange head, scratch logging): 121 forced builds walked
55,145 elements, about 460 each, the whole page every time. The elements the writes reached
(written, inserted subtrees, and their ancestors to the root, shadow hosts crossed) were 6,258 in
total: 11%. Median 22 per build, p90 53, max 2,120. The build stage (cascade and boxes) is 80-85%
of a forced build, layout 10-15%. The DirtySet was full on 118 of 121 (`shadow`), since 74% of
written and 97% of inserted elements are in shadow trees.

## What exists

- `DirtySet::compute(log, document, index)`: the elements a set of `MutationLog` records can
  restyle, or `full(reason)`.
- The per-view style memo (`STYLE_MEMO`, `RUSTKIT_RETAINED_STYLES=on`): replays an element's
  cascade when nothing it depends on was written.
- The kept unlaid tree (`ViewLayout::script_unlaid`) and `Engine::spliced_build` (TREE-REUSE PR 3,
  `=boxes`): builds only the written subtrees, walking down `restyle_plan`'s path, and puts each
  box where its old one was. Guards: running animations, a kept tree built while they ran, the
  script animation layer moved, an image arrived since.
- TREE-REUSE step (1): in `=boxes` a forced build keeps its tree (`keep_forced_tree_now`) for the
  end-of-task relayout to splice into. FORCED-LAYOUT-REUSE: the relayout paints the forced tree when
  nothing it read changed.

## The gap

1. The forced build sets the memo aside (`StyleMemoAside::take`) and cascades every element.
2. It never splices: only the relayout sets `splice_roots`. Two forced builds in one task, or a
   forced build after a published layout, each build the page from nothing.
3. It has no dirty set of its own: the `MutationLog` is taken at the end of the task, and holds every
   write since the last take, not since the tree the forced build would splice into.

## The change

1. **Two cursors (#2945, agreed with atlas-impl2).** The `MutationLog` keeps the frame's view
   (records since the last take, `full` past `MUTATION_LOG_CAP`) and a forced suffix (records
   since the last forced build that kept its tree, with its own `full` past the same cap).
   `ControlWrites` carries the suffix (`MutationLog::forced_since`). Every consumer of the published
   tree (`dirty_set`, LPF1, `layer_only`, the title check, the paint check) reads only the frame's
   view, which a forced build never changes: dropping records there would judge later writes
   against boxes that never showed the dropped ones, and compare `[attr*=..]` rules against the
   value at the forced read instead of the published one. Eviction: while the frame's view is not
   full the log keeps everything from the frame cursor (the suffix is inside it); once it is full
   the frame needs no records and only the suffix is kept, so after a load burst each forced read
   splices again (microsoft: 66 of 101 forced builds had no roots because of the sticky
   overflow). Unlogged marks: the dirty mark counts them (`unlogged_epoch`), and the suffix is
   full when the count moved since the last forced build, not until the frame takes the log.
2. **The base tree.** `script_unlaid` when it was built from the DOM the cursor marks: the previous
   forced build's tree in this task (`script_unlaid_unpublished`), or the published build's kept
   tree when no forced build ran since. Anything else (no kept tree, the guards above) builds in full,
   counted by reason as `LAST_SPLICE_MISS` does.
3. **The splice.** `DirtySet::compute` over the records since the cursor; not full, so its nodes are
   the written roots, and the forced build passes them as `splice_roots` to its own build
   (`lay_out_document_pass` takes them when `keep_forced_tree_now` is set, as it does for
   `retain_script_unlaid_now`). The memo is kept for the path elements instead of set aside. The
   spliced tree is kept again for the next forced build and the end-of-task relayout.
4. **Layout** stays a full pass over the spliced tree (10-15% today; INC5 only if that changes).
5. **The charge.** `last_build_elements` becomes the elements the build styled (path and root
   subtrees). The budget charges what was walked; the whole-tree layout pass is charged at
   1/8 of an element per box (its measured share), so a forced build is never free.

## Gate (decision needed)

The splice and the memo run only in `RUSTKIT_RETAINED_STYLES=boxes`, which is off by default:
`boxes-verify` still differs from a full build on 13 pages (RETAINED-STYLES-SPLICE). Two choices:

- (a) The forced splice rides the same flag, and `boxes-verify` compares each forced splice with a
  full build too. Safe; microsoft gains nothing at default until RETAINED-STYLES-SPLICE is closed
  and `boxes` is turned on. Recommended: it makes that row the critical path, and one flag means
  one verify gate.
- (b) A forced-only default-on switch. Faster to the win, but it ships the splice's 13 known
  differences on forced reads, where a wrong box is a wrong number script acts on.

## Tests

- Red (this branch, `forced_subtree_build_tests`): two inserts each followed by a read, in light DOM
  and in a shadow root. Chrome 148 values pass today; the builds walk 413 and 415 elements, limit 24.
  The shadow case turns green only with step 1.
- With the fix: the same cases under `boxes-verify` with 0 splice differences
  (`splice_mismatches_for_test`); a sibling-combinator insert (`.a + p`, in the red already); an
  insert while a transition runs (full build, counted); an image arriving between two forced reads
  (full build).
- Two cursors (#2945): a forced read after a burst past the cap, and one after an unlogged mark
  (`attachShadow`), splice on the next small write (red before the second cursor: both build the
  page). Guards for the frame's view, written per atlas-impl2's cases: a width write, a forced
  read and a paint write in one frame; `style` A, B, a forced read, then C under a `[style*=A]`
  rule. Both compare every arm with a full cascade.
- Board: microsoft at 5 s, forced elements and over-budget scripts, both arms, `boxes-verify` arm
  for differences.
