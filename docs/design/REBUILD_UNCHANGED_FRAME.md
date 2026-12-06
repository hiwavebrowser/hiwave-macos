# REBUILD-UNCHANGED-FRAME (was REBUILD-SUBTREE-LAYOUT): what yahoo's relayouts spend, and what to build first (2026-12-06)

Renamed by Atlas (2026-12-06): an identical tree with render at 61% means the lever is not rebuilding or
repainting a frame that didn't change, not subtree layout.

Status: design note, no code. Measured on develop `dea790448` on a Linux lane machine (headless parity-capture under
Xvfb with lavapipe). Read `INCREMENTAL_LAYOUT_PLAN.md` (INC5) and `INCREMENTAL_RESTYLE.md` first.

The row, as asked: yahoo spends ~10 s per 60 s on ~100 timer-driven relayouts of the whole tree. Restyle and
relay out only the dirty subtree. Questions: what does incremental layout already have, why is it off, and
which of yahoo's relayouts have a dirty set small enough for a subtree path?

Short answer: on yahoo the box tree almost never changes (28 of 30 relayouts in a verify run), layout is 7% of relayout time, and the incremental
path that exists is 2.6x slower than the full one there. The first fix is one `PartialEq` (`CustomProperties`).
After that, the target is relayouts with nothing dirty, then the build. Subtree layout comes last.

## Inputs

- Recording: `yahoo_off.har`, a HiWave-side capture of www.yahoo.com, shield off, 2026-12-06 (sha256 `affca467…`,
  kept on the capturing machine only, per the HAR rule). Replayed offline with a scratch replay server on that machine
  (`replay_shim2`, not in the tree; `tools/replay/server.py` is the in-tree one), `--time-scale 0`, 60 s live,
  1280x800, `RUST_LOG=warn,rustkit_engine=info`.
- Binary: parity-capture at develop `dea790448` (parity profile).
- Runs: 6 with the flag off (3 from #1701's base arm, 3 from the off/on pair below), 3 with
  `RUSTKIT_INCREMENTAL_LAYOUT=on`, 1 with `verify`, 2 under `perf` with the flag on (flat, then DWARF call
  graphs, 15-30 s).
- Caveat: that machine renders with lavapipe (CPU), so `render_ms` and `svg_ms` here are larger than on a Mac's GPU.
  Build and layout don't depend on the GPU.

## 1. Where the relayout time goes (flag off)

Per 60 s, the mean of the 3 #1701 base runs (73-102 relayouts in the other three):

| stage | ms | share |
|---|---|---|
| build (style + boxes) | 3,120 | 29% |
| layout | 744 | 7% |
| display list + snapshot | 165 | 2% |
| render | 4,985 | 46% |
| svg | 1,545 | 14% |
| took_ms, all | 10,770 | |

Forced layouts in script tasks add another 6.9-9.4 s (129-148 of them). Those are the read side (#1669, #1699,
#1701), not this row.

**Subtree layout can save at most the layout share: about 0.7 s per 60 s on this box.**

## 2. What changes per relayout

Causes per run: `timer` 84 (each with `script_mutation`s: mostly `attribute`, some `child_list`), image events
6, the rest 1 each.

`dirty_nodes` (the restyle DirtySet) per run: **0 in 61**, 1-9 in 17, 10-99 in 4, 100-999 in 14.

`script_restyle` (the LPF short path) per run: `refused:empty` 32, `refused:not_paint` 21, `refused:full` 20
(`full_reason=root_or_body`), `refused:cause` 9, `hit` 10, `miss:script` 4.

By group, per run (n, took ms; build / layout / render+svg). Counts here and in 3a are per-run means over 3
runs, rounded, so rows can sum one off the total:

| would_path, script_restyle | n | took | build | layout | render+svg |
|---|---|---|---|---|---|
| subtree, refused:empty (dirty 0) | 32 | 3,673 | 1,003 | 282 | 2,249 |
| subtree, refused:not_paint | 21 | 2,191 | 628 | 181 | 1,320 |
| full, refused:full (root_or_body) | 20 | 2,189 | 611 | 173 | 1,332 |
| subtree, hit | 10 | 1,080 | 362 | 0 | 691 |
| the rest | 14 | 1,636 | 518 | 109 | 937 |

**The box tree doesn't change.** With `RUSTKIT_INCREMENTAL_LAYOUT=verify` (1 run, 30 relayouts; verify runs
both passes, so fewer relayouts fit in 60 s), the fresh unlaid tree diffed equal to the retained one in **28
of 30** (`inc_layout=unchanged`, ~830 boxes compared: 28 of the 29 after the first layout). The other two were 1
`abspos_on_path` and the first layout (`no_retained`). (An earlier draft said 29 of 30; the outcome counts are
14 + 7 + 3 + 2 + 1 + 1 `unchanged`.) There were 0 `skip hint, but the build changed` warnings. Yahoo's timer ticks write
attributes and swap children whose boxes come out the same; most of them are read by no selector at all.

## 3. What exists, and why it is off

INC5 (`INCREMENTAL_LAYOUT_PLAN.md`) built these behind `RUSTKIT_INCREMENTAL_LAYOUT` (default `off`):

- **Stage 1:** retained trees, a box-tree diff and verify mode.
- **Stage 2:** hoisting, boundaries, several roots, the skipped build for script-only relayouts with an empty
  DirtySet, and reuse of the published tree.
- **Stage 3:** in part.
- **Stage 6a.**

Since then the restyle side has landed more, outside that flag: the LPF short path (`script_restyle`), subtree
box splicing (RESTYLE_BUILD, BOXES-DIFF), the layout memo and style sharing.

**Why it is off: on yahoo, `on` is much slower than `off`.** Develop `dea790448`, `yahoo_off.har`, 3 runs each,
interleaved:

| | off | on |
|---|---|---|
| relayouts / 60 s | 73-102 | 32-33 |
| layout stage, all relayouts | 0.76-0.88 s | **11.0-12.7 s** (~350 ms each) |
| forced layouts (count, ms) | 129-148, 6.9-9.4 s | 78, **33.2-33.8 s** |
| total (relayouts + forced) | 18.1-18.5 s | **47.9-49.1 s** |
| live turns | 110-137 | 32-33 |
| `inc_layout` | | `unchanged` 28, fallback 2-3, `skipped_build` 2 |

An `unchanged` relayout spends 330-460 ms in the layout stage, where the full layout takes ~9 ms.

**The cause is `CustomProperties`' equality.** The profile (`perf --call-graph dwarf`, flag on, 15 s) puts
`rustkit_css::CustomProperties::to_map` at **20% inclusive**, with `String::clone` 20% and `Vec::clone` 18%
under it, then `<CustomProperties as PartialEq>::eq` and `HashMap::eq`. The flat profile is malloc, free,
SipHash and `HashMap::insert`. The equality is:

```rust
impl PartialEq for CustomProperties {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other) || self.to_map() == other.to_map()
    }
}
```

`to_map` merges the whole inherited chain into a new `HashMap<String, String>`, cloning every key and value.
The box-tree diff compares every box's style inputs. Through `ComputedStyle`'s `Arc<CustomProperties>`, that
runs this equality. (This caller chain is read from the code; the profile names the functions, but I did not
attribute their samples to `rustkit_layout::incremental::relayout` frame by frame.) Two builds make fresh `Arc`s, so `ptr::eq` never holds across builds. Every compared box pays two
full chain merges, and Tailwind v4 pages (yahoo) put dozens of `--tw-*` variables on every element. The
forced layouts (33 s with the flag on, against 7-9 s off) probably pay the same cost; not attributed.

The batch 59 A/B and the INC5 corpus didn't see this: their pages carry few custom properties. The plan's
timing table (2026-11-11) predates Tailwind-heavy pages in our sets.

## 3a. Shield on: the empty-dirty skip is mostly a shield-off win

The same develop binary on `yahoo_on.har` (shield on, sha256 `f470ceac…`), 3 runs (#1701's base arm), per 60 s:
116 relayouts, 13,973 ms: build 5,034, layout 603, render 5,522, svg 2,344.

- `script_restyle`: `hit` 57, `refused:not_paint` 24, `refused:full` 21, `refused:cause` 9, `refused:empty`
  **2** (shield off: 32), `miss:script` 2.
- `dirty_nodes=0`: 31 (shield off: 61). Most of them go `refused:full`, not `refused:empty`.

The shield-off `refused:empty` relayouts come mostly from scripts the shield blocks, as #1669's did (the empty-dirty
skip is #1669's mechanism, and #1669 cost yahoo's Scout box). Shield on, the `refused:empty` relayouts (6 in 3 runs)
take 0.31 s per 60 s in all stages, of which build 0.11 s, layout 0.03 s, render + svg 0.15 s: that bounds what
skipping them saves shield on. Any change in this area keeps the Scout gate: a stable rail check on today's recordings
(live4's rail hash doesn't apply to them).

## 3b. Render runs for every relayout, changed or not

Read from the code (`Engine::render`, develop `dea790448`), not measured: a frame is "moved", and is committed
and presented, when its `frame_generation`, navigation or scroll offset changed. Every relayout bumps
`frame_generation` (7 sites in `lib.rs`, 9 in the crate). Nothing compares the new display list with the last one, so a relayout whose
display list is identical still uploads, executes and presents. `DisplayList` (`rustkit-layout`) derives only
`Debug` and `Clone`: a compare needs an equality or hash over its paint commands (floats, image handles).

Shield on, render + svg is 7.9 s of 14.0 s per 60 s on this box (lavapipe). The fraction of yahoo's display lists
that come out identical is the next number to measure. A count needs only a hash logged per relayout, with no
skip.

## 4. Proposal, in order

0. **UNCHANGED-FRAME-COUNT (measurement, no behaviour change).** Log a display-list hash per relayout
   and count identical consecutive lists on both recordings. That's the size of the render half.
1. **CUSTOM-PROPS-EQ (small, first).** An equality that doesn't allocate:
   - `Arc::ptr_eq` on the layers;
   - otherwise walk both chains: equal `own` entries at every layer down to a shared layer or both ends means
     equal merged views;
   - anything else decides nothing (an `own` layer can override or mask exactly what differs below it, and
     another layering can hold the same values), so both WHOLE chains are merged and compared. The walk can only
     answer "equal"; "not equal" always comes from the merged views. (#1704 R1 found a first version that
     answered "not equal" from the parents alone.)

   Also worth checking: whether the build can keep the `:root` layer's `Arc` across builds when the sheets are
   unchanged (sheet-keyed), so most chains share their big bottom layer and compare by pointer.

   - Red test: two equal styles from two builds compare equal with 0 `to_map` calls, or under an allocation
     bound.
   - Then re-measure yahoo with the flag `on` vs `off` on BOTH recordings, in total frame work (build + layout
     + render + svg) per 60 s, with the Scout gate. Before this fix, an on/off comparison measures the
     equality's cost and nothing else.
   - This also cuts any other diff or `PartialEq` user of `ComputedStyle` (the LPF short path's compare,
     style sharing's verify).
2. **NOTHING-DIRTY-SKIP.** 61 of ~97 relayouts per minute have `dirty_nodes=0`; 32 of them (3.7 s on this box)
   are `refused:empty`. INC5 stage 2's skipped build covers only script/timer/scroll/observer causes with a
   non-`full` empty DirtySet, and only with the flag `on`. Two steps:
   - with item 1 in, decide whether the skipped build can leave the flag (verify showed 0 skip violations on
     yahoo; the A/B and the engine suite in verify decide);
   - skip the **render** too when nothing is dirty and nothing animates: the 2 `skipped_build` relayouts still
     rendered (~105 ms each on lavapipe). Needs a check that no paint input moved (animations, images,
     scroll, caret).
3. **ROOT-OR-BODY-FULL.** 20 relayouts per minute take `would_path=full` with `full_reason=root_or_body`,
   mostly `child_list` mutations under `<body>`. Find which elements they are (shapes only), and whether a
   body-child insert can take the subtree path.
4. **The build for `not_paint` relayouts** (21 per minute, ~0.6 s build): BOXES-DIFF splice coverage.
5. **Subtree layout** (INC5 stages 4-6): last. On yahoo the tree is unchanged in 28 of 30 relayouts, and
   `unchanged` already skips layout once item 1 makes the diff cheap.

What items 2-5 are worth on a Mac depends on its render share. ZeuzGb's stage split on aftermath (GPU) would
set their order.

## 5. Not measured

- Shield on, with the flag: only the flag-off counts in 3a are shield on.
- Mac or GPU stage split, youtube, x.
- Item 1's fix itself: no code yet. The profile names the function; the size of the saving is the red
  test's and the re-measure's job.
