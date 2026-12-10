# C2X-STYLE-RC: layout boxes share one computed style

Status: design, revised after the R2 read (review 6275871477). No code yet. Row: C2X-STYLE-RC (census2x).

## Why

C2X-STYLE-SHARE showed that the style build is memory-bound, not cascade-bound.

Raising the share hit rate on elements-load-2x from 2.2% to 37.6% left `build_ms` unchanged, because a hit still copies a whole `ComputedStyle` (about 1.5 KB).

The build was sample-profiled: elements-load-4x on the boxed-share build (#1834), 1,002 self samples inside `build_layout_from_document`; the script is `docs/diagnostics/2026-12-10/style_rc/profile_build.py`.

| self time in the build | share |
|---|---|
| malloc, free, memmove, clones, drops (all memory traffic) | 52% |
| the cascade's own work (`compute_style_for_element` self) | 21% |
| other (matching, box building, text) | 27% |

Of the memory traffic, the part that **is** `ComputedStyle` copies, by caller:

- `StyleShareScope::drop`: dropping every style the share cache stored, one per miss. 94 samples, about 9% of the build.
- Clones into and out of the share and match caches, under the thread-local `with`. At least 19 samples come from `ComputedStyle::clone` alone. The rest of the 112 samples under these thread locals is map work.
- Memo and pseudo-element clones (`FnOnce` clone, `memoized_pseudo_style`, `note_boxless_style_as`): about 25 samples.
- `LayoutBox::new` boxing the style: 15 samples. This allocation stays in the new design, but there is one per distinct style, not one per box.

**Expected savings: at most 15% of `build_ms`**, and less on the census pages.

Where it comes from:
- **Misses.** A miss stops copying its style into the share cache, and the scope's drop stops freeing that copy: the 9% under `StyleShareScope::drop` plus about 2% of store clones. Every page gets this.
- **Memo and pseudo-element clones:** about 2.5%.
- **Hits.** A hit becomes a refcount increment instead of a 1.5 KB copy. This is worth something only where hits are common: wikipedia hits 88%.

On the census elements pages, which hit only 2.2%, the gain is the miss half alone: **about 10% of `build_ms`**. Hits add nearly nothing there, and `LayoutBox::new` still allocates one style per box, because nearly every style is distinct.

This is not the 45% upper bound from the first profile. That figure counted all memory traffic, and box, `Vec` and `String` allocation does not go away. All of the above holds only if the copy-on-write copies stay rare; the next section is about keeping them rare. The figures will be measured against develop before the PR is ready, in the **release profile** (`cargo build --release`, what ships, not `parity`), interleaved with the order alternated and load1 recorded under 10, on elements-load-2x and -4x and on wikipedia and github replays.

## The change

`LayoutBox::style` changes from `Box<ComputedStyle>` to `SharedStyle`, a newtype around `Rc<ComputedStyle>`:

- `Deref<Target = ComputedStyle>`: reads are unchanged at every call site.
- **No `DerefMut`** (changed after R2). A write is an explicit `style.make_mut()`, which clones only while another box or cache holds the style, and counts each clone in `style_cow_clones` (see Gate). With `DerefMut`, every `&mut style` would quietly become a copy. R2 found that the build takes such a borrow on every element, so an implicit copy would happen on every share hit and cancel the win.
- So the write sites change by hand: 96 in `rustkit-layout` and 36 in the engine, each `box.style.x = ...` becoming `box.style.make_mut().x = ...`. The edit is mechanical, but the compiler lists every site, and each one is reviewed against the rule in the next section.
- **A style that is fully replaced gets a new `Rc`** (`style = SharedStyle::new(fresh)`), never `*style.make_mut() = fresh`, which would clone the old style and then throw the clone away. The sites: TRANS-F's second cascade (`*style = fresh` in the element walk), `flex.rs`'s `inner.style = Box::new(ComputedStyle::new())`, and the tests' box builders.
- `Rc`, not `Arc`: the box tree is already `Rc<LayoutBox>` (`view.layout`) and single-threaded. Phase 1 checks that `pass_memo` and the presenter never take a `ComputedStyle` across threads; if one does, the type becomes `Arc` at the cost of atomic refcounts.

The caches then hold `SharedStyle`, not copies:

- **Style share** (`StyleShare::styles`): a miss stores the `Rc` (a refcount increment, no clone) and a hit hands it out. The scope's drop decrements refcounts instead of freeing 1.5 KB per miss.
- **Style memo** (`StyleMemo`, the load memo and `RUSTKIT_RETAINED_STYLES`): same.
- **Pseudo-element styles** (`memoized_pseudo_style`, `create_pseudo_element`): same.
- **Anonymous boxes** that take their parent's style unchanged (49 `LayoutBox::new(.., style.clone())` sites): an `Rc` clone. Sites that build a new style (`ComputedStyle::inherit_from`, display fixes) are unchanged.

## Where a style changes after the cascade

**Rule:** a step after the cascade reads through `&` and calls `make_mut` only when it would change a value.

### Unconditional mutable borrows today (R2 item a)

These take `&mut ComputedStyle` on every element, whether or not they change anything. Under `DerefMut`, each would copy on every share hit.

1. **`animate_style`** (`layout_ctx.rs`), called right after the share lookup for the element and for each `::before` and `::after`. On an element that does not animate, it writes only through:
   - `Animations::on_style`, which calls `zero_width_of_borderless_sides`. That function writes `border-*-width = 0` on every `none` side, even when the width is already 0. The cascade has already zeroed them (`compute_style_for_element` calls it too), so for an element with no animation this write never changes anything.
   - `transitions_update`, `animations_update` and `transitions_overlay`, which take `&mut` but return early when there is nothing to do.
   - `apply_script_layer`, which returns at once when there is no script layer.

   **Change:** `animate_style` takes `&mut SharedStyle` and works out `may_animate` from `&*style` first, as it already does. When that is false, it runs `on_style`'s bookkeeping (`seen`, `cancel_node` for `display: none`) on `&ComputedStyle` and returns without borrowing mutably. Only an element that animates, or may, calls `make_mut`, and it owns its style today anyway. `zero_width_of_borderless_sides` writes only a width that is not already 0.
2. **`::before` / `::after`:** `before_style.as_mut()` and `after_style.as_mut()` go into `animate_style` for every element that has a pseudo style. With item 1 these borrow mutably only when the pseudo-element animates. `pseudo_element_box` makes the text child's style (`text_style.content = None`), a real write, so it stays one new style per pseudo-element, as today.
3. **`resolve_computed_values`**, called on every element after `animate_style`:
   - `style.font_size = mem::replace(..)` writes every time. It changes the value only for `em`, `%`, `rem`, `0` and viewport or math sizes.
   - `apply_fixed_font_default`.
   - Line height taken from the parent.
4. **Blockification and its flags** in the element walk:
   - `style.abspos_was_inline_level = ..` is written on every element.
   - `style.float = None` for out-of-flow boxes.
   - `style.display = style.display.blockified()` for flex/grid items, floats, out-of-flow boxes and `<html>`. It writes even when the display is already block.
5. **`<img>` width/height hints:** these write only when the hint applies, so they are already conditional.

Items 3 and 4 are not idempotent. For example, `abspos_was_inline_level` reads the display that blockification then changes, so "write only if changed" applied to the bare cascade would still copy on every hit whose fix changes a value (any `font-size: 1.2em` rule). The fix is to share their result:

- **The share entry keeps the fixed style next to the bare cascade:** `(id, bare: SharedStyle, fixed: Option<SharedStyle>)`. Items 3 and 4 depend only on the bare style, the parent style, the tag and the parent's display. All of these are in `StyleShareKey` (`parent`, `tag`) or are the same for the whole build (viewport, root font size).
- The first element with a key computes `fixed` and stores it.
- A hit on an element that does not animate takes `fixed` as it is: no fixes, no copy.
- An element that animates, an `<img>` whose hint applies, or a hit with no `fixed` yet takes the bare style, applies the fixes through `make_mut`, and pays one copy. That is today's cost.
- `RUSTKIT_STYLE_SHARE=verify` also checks `fixed` against fixes applied fresh.

### Writes that stay copy-on-write

Each of these is a `make_mut`, so it clones only that box's style, and only when the style is shared. Each gets a test where two boxes share one style, the change hits one box, and the other box must not change.

6. **Animations and transitions**, when they write: the memo's `Rc` keeps the cascade's own result automatically ("after the memo, so the memo keeps the cascade's own result").
7. **Inline style:** part of the cascade and of the share key (`inline`). Nothing writes it afterwards.
8. **Layout's own writes** (96 sites: `width`, `height`, `display`, `flex_direction` and others on anonymous and table boxes, sticky and absolute fixes). A box that layout writes ends up owning its style, as today.
9. **The paint-only paths** (`copy_paint_only`, `copy_changed_paint`, `copy_all_paint`, `copy_transform_and_opacity`): they write into the laid-out tree's styles. Boxes in that tree may share a style with each other, with the caches, and with #1825's kept tree. `make_mut` clones each box it writes. That matches today's cost per changed box, and unchanged boxes cost nothing.

## Interactions

- **Retained styles** (`RUSTKIT_RETAINED_STYLES`, off by default): the memo holds `SharedStyle`. A replayed build hands out `Rc` clones. The verify mode compares by value as today.
- **#1825's paint path and its kept tree:** the kept tree and the new build would share every unchanged style with the caches. A test pins this: a style shared by a kept-tree box and a laid-out box survives a paint-only copy into the laid-out box unchanged in the kept tree, and the kept tree's comparison still sees the old value. The kept tree's extra memory (about 148 MB on elements-load-2x, almost all styles) falls to boxes only, about 30-40 MB. That is the main memory win and makes the R1 RSS concern smaller.
- **The style-share verify mode** (`RUSTKIT_STYLE_SHARE=verify`) still compares fresh with shared by value.
- **Style equality fast paths:** `Rc::ptr_eq` can answer "same style" before a field-by-field compare (`declared_restyle_needs_layout`, `restyle_needs_layout`, LPF1's compare). This is optional, phase 3.

## Risks

- **A hidden write that is not a `DerefMut`**, such as `unsafe` code or a raw pointer into a box's style: phase 1 greps for `as *const ComputedStyle` and `ptr::`. The share code already uses a style's address as identity (`StyleShareParent`). That address becomes the `Rc` address, which is stabler than before.
- **Clone storms:** a pass that writes every box (layout writes `width` on many anonymous boxes) clones each shared style once. That is no worse than today, where every box already owns its copy, but it cancels the win. The `style_cow_clones` gate below catches it.
- **Diff size:** without `DerefMut`, the 132 write sites change by hand, besides the constructors and caches. Expect phase 1 at roughly 300-400 lines, most of them a one-token `make_mut()` edit. It carries a `large-diff:` line and this note.

## Gate: copy-on-write copies (R2 item c)

- **`style_cow_clones`** is a P4 work counter: incremented when `make_mut` really clones, i.e. when the `Rc` was shared. It is reported in the `Work counters` line and in frame stages.
- **Red-first tests** (red on develop through a test-only `ComputedStyle::clone` counter, green with the change):
  - A share hit on an element that does not animate makes zero `ComputedStyle` copies. The same holds for its `::before`.
  - Two siblings sharing a style: an animated one copies once, and the other keeps the shared `Rc` (`Rc::ptr_eq`).
  - TRANS-F's full replacement makes no copy of the old style.
  - A style shared between #1825's kept tree and the laid-out tree. A paint-only class write copies into the laid-out box only, and the kept box's style keeps its old value. The second toggle's comparison then still skips layout.
- **Measured gate** for every phase, in the release profile: `style_cow_clones` per build on elements-load-2x, wikipedia and github must be at most 2% of the boxes built. That leaves room for animated elements and layout's own writes on anonymous boxes. Above that, the phase stops and reports which sites copy before going on.

## Plan

1. **Phase 1:** `SharedStyle` in `rustkit-layout`, with no `DerefMut`; `LayoutBox` and the constructors; the conditional borrows in `animate_style`, the pseudo-elements, `resolve_computed_values` and blockification; the `style_cow_clones` counter and the tests above. No cache changes yet. Gate: the full engine suite; the box tree and display list byte-identical to develop on the 28 board replays and the census pages; and the copy counter at or under 2% of boxes.
2. **Phase 2:** the share cache (with its `fixed` slot), the memo and pseudo-element styles hold `SharedStyle`. Measure `build_ms` and RSS against develop as above. This phase claims the speed, against the ≤15% and ~10% figures. It is also gated on the copy counter.
3. **Phase 3 (optional):** `ptr_eq` fast paths in the restyle compares.

Each phase is its own PR off develop.
