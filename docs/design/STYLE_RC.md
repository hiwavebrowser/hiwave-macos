# C2X-STYLE-RC: layout boxes share one computed style

Status: design for review. No code yet. Row: C2X-STYLE-RC (census2x).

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

**Expected savings:** about 15-20% of `build_ms` on the census elements pages, and more where the hit rate is high (wikipedia hits 88%; a hit becomes a refcount increment). This is not the 45% upper bound from the first profile. That figure counted all memory traffic, and box, `Vec` and `String` allocation does not go away. The figure will be measured against develop before the PR is ready, interleaved, on elements-load-2x and -4x and on wikipedia and github replays.

## The change

`LayoutBox::style` changes from `Box<ComputedStyle>` to `SharedStyle`, a newtype around `Rc<ComputedStyle>`:

- `Deref<Target = ComputedStyle>`: reads are unchanged at every call site.
- `DerefMut` goes through `Rc::make_mut`: a write clones the style only while another box or cache holds it.
- So the 96 write sites in `rustkit-layout` and the 36 in the engine (`box.style.width = ...`, `&mut box.style`) compile unchanged. Only the constructors (`LayoutBox::new(.., impl Into<SharedStyle>)`) and a few pattern matches move.
- `Rc`, not `Arc`: the box tree is already `Rc<LayoutBox>` (`view.layout`) and single-threaded. Phase 1 checks that `pass_memo` and the presenter never take a `ComputedStyle` across threads; if one does, the type becomes `Arc` at the cost of atomic refcounts.

The caches then hold `SharedStyle`, not copies:

- **Style share** (`StyleShare::styles`): a miss stores the `Rc` (a refcount increment, no clone) and a hit hands it out. The scope's drop decrements refcounts instead of freeing 1.5 KB per miss.
- **Style memo** (`StyleMemo`, the load memo and `RUSTKIT_RETAINED_STYLES`): same.
- **Pseudo-element styles** (`memoized_pseudo_style`, `create_pseudo_element`): same.
- **Anonymous boxes** that take their parent's style unchanged (49 `LayoutBox::new(.., style.clone())` sites): an `Rc` clone. Sites that build a new style (`ComputedStyle::inherit_from`, display fixes) are unchanged.

## Where a style changes after the cascade

Each of these is a `DerefMut`, so it clones only that box's style, only when the style is shared. The list below is the audit for phase 1. Each item gets a test where two boxes share one style, the change hits one box, and the other box must not change.

1. **The walk's own fixes after the cascade:** font-size and line-height resolution, blockification (`unblockified`), `display: contents`, list markers. These run on the box's own style before its children inherit from it (`children_parent_style`). With sharing, the first such write clones.
2. **Animations and transitions** (`animate_style`, `take_custom_overlay`, script's animated layer): they write over the cascaded style after the memo has kept it ("after the memo, so the memo keeps the cascade's own result"). With `make_mut` the memo's `Rc` keeps the cascade's result automatically.
3. **Inline style:** this is part of the cascade and in the share key (`inline`). Nothing writes inline style afterwards.
4. **Pseudo-elements:** `::before` and `::after` compute their own style. `content` and quotes are applied to that copy.
5. **Layout's own writes** (96 sites: `width`, `height`, `display`, `flex_direction` and others on anonymous and table boxes, sticky and absolute fixes): `make_mut`. A box that layout writes ends up owning its style, as today.
6. **The paint-only paths** (`copy_paint_only`, `copy_changed_paint`, `copy_all_paint`, `copy_transform_and_opacity`): they write into the laid-out tree's styles. These trees are not shared with the caches once the build ends, but boxes inside one tree may share a style with each other. `make_mut` clones per box written. This matches today's cost per changed box, and unchanged boxes cost nothing.

## Interactions

- **Retained styles** (`RUSTKIT_RETAINED_STYLES`, off by default): the memo holds `SharedStyle`. A replayed build hands out `Rc` clones. The verify mode compares by value as today.
- **#1825's paint path and its kept tree:** the kept tree and the new build would share every unchanged style with the caches. The kept tree's extra memory (about 148 MB on elements-load-2x, almost all styles) falls to boxes only, about 30-40 MB. That is the main memory win and makes the R1 RSS concern smaller.
- **The style-share verify mode** (`RUSTKIT_STYLE_SHARE=verify`) still compares fresh with shared by value.
- **Style equality fast paths:** `Rc::ptr_eq` can answer "same style" before a field-by-field compare (`declared_restyle_needs_layout`, `restyle_needs_layout`, LPF1's compare). This is optional, phase 3.

## Risks

- **A hidden write that is not a `DerefMut`**, such as `unsafe` code or a raw pointer into a box's style: phase 1 greps for `as *const ComputedStyle` and `ptr::`. The share code already uses a style's address as identity (`StyleShareParent`). That address becomes the `Rc` address, which is stabler than before.
- **Clone storms:** a pass that writes every box (layout writes `width` on many anonymous boxes) clones each shared style once. That is no worse than today, where every box already owns its copy. The P4 work counters get a `style_cow_clones` counter so this shows up.
- **Diff size:** the newtype keeps call sites, but the constructors and caches touch about 100 lines in `rustkit-layout` and the engine. Expect a PR well over 150 lines; it carries a `large-diff:` line and this note.

## Plan

1. **Phase 1:** `SharedStyle` in `rustkit-layout`; `LayoutBox` and the constructors; the audit tests for items 1-6. No cache changes yet. Gate: the full engine suite, and the box tree and display list byte-identical to develop on the 28 board replays and the census pages.
2. **Phase 2:** the share cache, the memo and pseudo-element styles hold `SharedStyle`. Measure `build_ms` and RSS against develop as above. This phase claims the speed.
3. **Phase 3 (optional):** `ptr_eq` fast paths in the restyle compares.

Each phase is its own PR off develop. Red first means a counter test, for example "a share hit allocates no `ComputedStyle`" (a test-only allocation counter on `ComputedStyle::clone`), red on develop.
