# MotionMark gap: where HiWave's frame goes, subtest by subtest, against Chrome (2026-12-17)

> **Correction, 2026-12-25:** HiWave's MotionMark figures here come from a frame of 300x150 instead of 900x600 (every
> build before 83788c161, #2173, gave a frame sized by a stylesheet 300x150). They are too high and not comparable with
> Chrome's or Ladybird's, nor with later HiWave figures. Speedometer and JetStream are not affected.
> The records of Chrome's runs do not say what size its frame had.

The owner's goal (2026-12-16): MotionMark 1.3.2 at or above Chrome (and Ladybird). This is the
measurement a plan rests on: scores per subtest, per-frame time by stage at fixed complexity
(the 2026-11-17 method, `docs/diagnostics/2026-11-17/motionmark_stage_split.md`), what moved since
11-17, and a ranked list of work items priced from the stage times. No fixes here.

## Short answer

- **Same machine, same day: HiWave 289.1 vs Chrome 12,068, a 41.7x gap**, not the 28x the README
  shows. The README's Chrome figure (8,082) was measured on the MacBook on 11-12/13; HiWave's 286 is
  aftermath. HiWave N=2 (287.9 and 290.2; a third run is excluded, below); Chrome for Testing 148
  on aftermath scores 12,057-12,142 (N=3). The README's Chrome
  row should be re-based to aftermath (or carry the machine).
- **The 286 is one subtest's artefact on top of real costs.** Design scores **1** in both kept runs
  (11.2 in the excluded third) and in every nightly run since 12-13. MotionMark's score is the geometric
  mean of 8 subtests, so Design at 1 vs ~20 is the difference between ~290 and ~410: the nightly
  history is bimodal on Design alone (12-03..12-12: 278-442, all of the spread from Design 1..29).
  Design's own steady-state cost would put it near 190 (model below); its score is set by long
  frames when the ramp changes the element count, not by the steady frame.
- **Since 11-17 the steady frame got 3x to 65x cheaper** on every DOM subtest (Multiply 1000:
  1,149 -> 69 ms per presented frame; Leaves 1000: 923 -> 33; Design 1000: 688 -> 118; Suits 1000:
  hung -> 29 ms). The 11-17 headline ("the gap is script on 7 of 8") no longer holds: the style
  write went native (#1264) and the second animation round is mostly gone below 1000 elements.
- **Where the frame goes now, at 1000 elements** (dominant stage, share of HiWave's busy time per
  presented frame):

| subtest | dominant stage now | share | runner-up | Chrome does instead |
|---|---|---:|---|---|
| Multiply | style + box build (full rebuild for transform/colour writes) | 55% | script 41% (JS 17%, host 23%) | restyles only the written elements, no layout; transform/opacity go to the compositor |
| Canvas Arcs | canvas CPU raster (tiny-skia, in the display list stage) | 77% | script 22% (JS 16%) | records the draw calls, rasterizes on the GPU (GPU process) |
| Leaves | script (JS 35%, host 40%) | 75% | style + box build 18% | 0.54 ms of script for 1000 leaves; transform/opacity writes restyle only those elements and skip layout |
| Paths | script 55% (JS 43%) | 55% | canvas CPU raster 43% | GPU raster; V8 JIT for the page and binding code |
| Canvas Lines | canvas CPU raster | 51% | script 47% (JS 36%) | GPU raster |
| Images (100) | JavaScript (Boa) | 96% | - | V8 JIT runs the per-pixel loop ~25x faster |
| Design | style + box build 38%, layout 22%, unclaimed 13% | - | script 20% | text laid out once; only moved after |
| Suits | SVG pre-pass 33% + display list 25% | 58% | script 33% | SVG painted from cached display items; style 0.9 ms |

- **JavaScript execution bounds the reachable score without the JIT.** If every non-JS stage cost
  nothing and Boa stayed as fast as today, the geometric mean would top out near **2,400** (about
  20% of Chrome's 12,068). Images is already at that wall (JS is 98% of its frame); Paths and Canvas
  Lines' JS alone caps them at 6-7% of Chrome. In log terms that is **~43% of today's gap** (5x of
  the 42x) unreachable with the JIT paused. Part of "JS" is our own binding shims
  (`web_canvas.js`, the DOM wrappers), which can be cut without a JIT; the instrument does not
  split them from the page's code (see Limits).

## What was run

- **Machine:** aftermath only, through the serial gate queue (`~/gate-queue`), each run a timed run
  under `gate_busy.sh` (waits for 30 s with no CI job, no build or app outside the job; holds
  `gate.busy`; a run that a CI job or outside build ran beside is set aside and made again). Every
  kept run started at a 1-minute load below 3 (`run.py --max-load 3`); start loads 0.37-2.87.
- **HiWave:** `parity-capture`, release profile, the gate's banked binary for batch 239, whose tree
  equals develop `f796aeefa` (`e42b0a222`); binary sha1 `4126d1da4bcc`. Tools (`tools/stress/run.py`,
  `frame_stages.py`) from the same commit. Engine flags as the nightly: `HIWAVE_NESTED_CONTEXTS=1`,
  `HIWAVE_RUSTKIT_CHROME=1`, `HIWAVE_CONSOLE_LOG=1`. 11-17 used the parity profile (no LTO); this
  uses release, as the nightly does.
- **Chrome:** Chrome for Testing 148.0.7778.216 (the repo pin, sha1 `d7c8cd59c2a0`), headless.
- **Suite:** MotionMark 1.3.2 at the pin (`0e740d50`), local copy, loopback server; every record's
  offline checks clean.
- **Full suite:** 3 HiWave and 3 Chrome runs, interleaved (H, C, H, C, H, C), 2026-12-16 22:56-23:35.
  HiWave run #1 is excluded (CI overlap, below), so HiWave is N = 2; it was not re-run.
- **Fixed complexity:** each of the 8 subtests at 10, 100 and 1000 elements with the suite's fixed
  controller (`run.py --only S --complexity N --test-interval 10`, 15 s at 1000, `--frame-stages`).
  N = 1 run per engine at 10, N = 2 per engine at 100 and 1000; engines interleaved per cell.
  96 kept runs, 2026-12-16 23:49 - 2026-12-17 05:42 (four chunks; the queue ran other jobs between).
  Tables give the median and, for N = 2, both values (min-max). Wall-clock numbers are report-only;
  nothing here is a gate.
- **Set aside:** 3 Chrome fixed runs (Design 100 #2, Canvas Lines 1000 #1, Images 100 #2) had a CI
  job start beside them; each was set aside by the watcher and run again. A fifth chunk (the GPU
  canvas flag, below) ran beside CI builds at 05:52-05:57 on 12-17 and is **not used**; it is queued
  again behind the next batch gate (mmgap-6b).
- **CI check per chunk** (coordinator's ask): the watcher (`gate_busy.sh`) checks for the CI
  account's cargo/rustc processes and the CI markers before and during each run; it cleared every
  kept run. Cross-check against GitHub's own job times on the aftermath runners (`gh api .../jobs`,
  runner names `aftermath*`): no aftermath CI job overlaps any kept fixed-complexity run (chunks at
  23:41-00:11, 00:11-00:38, 02:12-02:36 and 05:11-05:42 local time; the jobs at 23:43-23:47, 00:17-00:19,
  02:32 and 05:29 fell in waits the watcher held or in the three set-aside runs). Start loads of the
  kept fixed runs: 0.37-2.87 (1-minute), end loads 0.54-2.56. One overlap of about 1 s: a 29 s CI compile job started as full-suite HiWave run #1
  (`full-hw-1`, 396.4) ended. The watcher did not flag it, but under the rule above it counts as run
  beside CI: it is **excluded** (marked so in `motionmark_gap.json`, with the reason) and the full-suite
  HiWave figures are N = 2. A live process count was not sampled during the chunks; the CI-account rustc
  count was 4-7 at 05:56-05:57 (mmgap-6's window), when that chunk was stopped.
- **Model** (for the estimates): per subtest, HiWave's busy time per MotionMark frame (busy per
  presented frame divided by the rAF ticks it carried) is fitted as a line through the 100 and 1000
  cells (Images: 10 and 100; its 1000 cell hung). The score is read as the element count where that
  line crosses 16.67 ms (ticks as measured, not rounded). It reproduces the measured median score
  (N = 2) within 11% on 6 of 8 subtests (Arcs 1,111 vs 1,012, Leaves 984 vs 998, Paths 3,226 vs 3,423,
  Lines 2,163 vs 2,050, Images 46 vs 51, Suits 979 vs 1,003); it does **not** on Multiply (424 vs 135)
  and Design (193 vs 1), whose scores
  are set by the ramp's long frames (below). A work item is priced by taking its stage out of both
  cells, refitting, and taking the ratio; the overall factor is the geometric mean of the 8 ratios.

## 1. Scores per subtest, same machine

Full suite, aftermath. HiWave: median (min-max) of N = 2 (`full-hw-1` excluded); Chrome: median
(min-max) of N = 3. "Share of gap" is the subtest's ln(Chrome/HiWave)/8 over ln(12,068/289.1): how
much of the overall log gap it carries.

| subtest | HiWave | Chrome 148 (aftermath) | Chrome 148 (MacBook, 11-12/13, README's) | gap | share of gap |
|---|---:|---:|---:|---:|---:|
| Multiply | 135.2 (124.5-145.9) | 8,325 (8,325-8,325; the subtest's cap) | 6,420 | 62x | 14% |
| Canvas Arcs | 1,011.5 (1,005.3-1,017.6) | 49,557 (49,152-49,800) | 31,338 | 49x | 13% |
| Leaves | 997.6 (992.5-1,002.7) | 7,650 (7,632-7,670) | 5,399 | 7.7x | 7% |
| Paths | 3,422.6 (3,403.2-3,442.1) | 122,215 (121,892-122,756) | 78,997 | 36x | 12% |
| Canvas Lines | 2,050.3 (1,977.5-2,123.1) | 116,553 (115,773-116,554) | 70,572 | 57x | 14% |
| Images | 51.1 (48.1-54.1) | 1,234 (1,206-1,250) | 799 | 24x | 11% |
| Design | 1.0 (1.0-1.0) | 1,300 (1,233-1,307) | 827 | 1,300x | 24% |
| Suits | 1,003.0 (962.2-1,043.7) | 6,466 (6,457-6,469) | 4,664 | 6.4x | 6% |
| **overall** | **289.1 (287.9-290.2)** | **12,068 (12,057-12,142)** | 8,082 | **42x** | |

The nightly (12-16 02:00, develop `116c462f2`, the README's 286) had 285.6 and 286.6 with Design 1.
Every subtest but Design has been flat since 12-03 in the nightly (Multiply 115-162, Arcs 969-1,107,
Leaves 917-1,095, Paths 3,205-3,533, Lines 1,858-2,121, Images 38-54, Suits 814-1,102).

**Design's score.** MotionMark scores a subtest by a two-segment regression of frame length against
complexity over all ramp samples (bootstrap median of the change point). HiWave's Design ramps hold
60 fps only to ~15-35 elements, and its frames carry 37-70 ms spikes even at 1-14 elements (`max_ms`
in the records). With spikes at the low end the fit puts the change point at the minimum (1). Per-ramp
change points in the same runs are 1-180 (median ~20). The nightly shows the same since 12-13; before
that, Design was 1 in about a third of runs and 3-29 otherwise.

**Multiply's score** has the same cause, milder: at 1-58 tiles its ramp frames average 18-19 ms with
45-60 ms spikes, while the fixed-complexity frame at 10 and 100 tiles is 5-6.5 ms of work with no
frame over 23 ms. So the long frames come with changing the tile count, not with drawing the tiles.
The ramp changes the count every interval: Multiply switches tiles between `display: none` and
`display: block`; Design toggles `visibility` and clones and inserts new text elements. MotionMark
leaves the mutation frame itself out of the fit; the cost that lands on the frames after it is in. At high counts the ramp frames meet the steady-state
line (926-1000 tiles: 36 ms measured, 34 ms by the model).

## 2. Per frame by stage, and what moved since 11-17

The full per-cell tables (all 8 subtests x 10/100/1000, every stage, both engines, N and range, and
the 11-17 figures beside them) are at the end ([Tables](#tables)). This is the 1000-element column
(Images: 100), HiWave ms per presented frame unless marked:

| subtest | HiWave busy/presented frame, 11-17 (MacBook) | now (aftermath) | ticks/presented frame now | Chrome main thread now | HiWave/Chrome per MotionMark frame |
|---|---:|---:|---:|---:|---:|
| Multiply 1000 | 1,148.7 | 68.9 (68.4-69.3) | 1.98 | 3.73 | 9.3x |
| Canvas Arcs 1000 | 63.8 | 15.1 (15.08-15.12) | 0.99 | 0.81 | 18.6x |
| Leaves 1000 | 922.8 | 32.6 (32.3-32.9) | 1.93 | 2.75 | 6.1x |
| Paths 1000 | 12.2 | 6.39 (6.36-6.43) | 1.00 | 0.68 | 9.4x |
| Canvas Lines 1000 | 41.1 | 9.24 (9.22-9.25) | 1.00 | 0.90 | 10.3x |
| Images 100 | 128.0 | 63.3 (62.3-64.2) | 1.89 | 3.35 | 10.0x |
| Images 1000 | hung | hung (2/2: 9 frames, 1.39 s of script each) | - | 15.7 | - |
| Design 1000 | 688.4 | 118.4 (116.4-120.5) | 2.00 | 10.67 | 5.5x |
| Suits 1000 | hung | 29.0 (28.8-29.1) | 1.71 | 2.73 | 6.2x |

The two columns are on different machines (11-17 predates aftermath); the moves (2x to 28x per
presented frame) are far past any machine difference. Chrome's "main thread" is its renderer main
thread only; its compositor, GPU and display threads run in parallel (in the tables).

**Per element, per MotionMark frame, the 100-to-1000 slope** (fixed costs drop out), HiWave now:

| subtest | µs per element per MotionMark frame | of which JS | host | build | layout | display list (incl. raster) | svg | other |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Multiply | 31.4 | 5.7 | 7.8 | 18.9 | 0.1 | 0.1 | 0 | 0 |
| Canvas Arcs | 12.0 | 1.8 | 0.7 | 0 | 0 | 9.7 | 0 | 0 |
| Leaves | 13.7 | 5.0 | 5.9 | 2.2 | 0 | 0.2 | 0 | 0.3 |
| Paths | 4.6 | 1.9 | 0.6 | 0 | 0 | 2.2 | 0 | 0 |
| Canvas Lines | 6.4 | 2.2 | 0.7 | 0 | 0 | 3.8 | 0 | 0 |
| Images (10-100) | 309.4 | 298.7 | 5.6 | 1.3 | 0.1 | 1.5 | 0 | 0 |
| Design | 52.7 | 7.1 | 4.4 | 20.4 | 14.6 | 3.0 | 0.8 | 1.9 |
| Suits | 13.7 | 4.0 | 1.0 | 0 | 0 | 3.1 | 4.7 | 0.3 |

(Per element = (cell 1000 - cell 100) / 900, every stage divided by the rAF ticks the presented frame
carried, so it is per MotionMark frame; Images uses 10 and 100. Slopes within +-0.6 of 0 are shown as 0.
Chrome's script slope, same method: 0.6 µs per element on Multiply, 0.3 on Leaves, 0.4 on Arcs, 0.5 on Lines.)

## 3. The dominant stage per subtest, what Chrome does, and the RustKit code path

- **Multiply: style + box build** (38.1 ms of 68.9 at 1000; 40 µs per tile per presented frame vs
  Chrome's style 0.73 µs). Every frame the page writes three inline styles per visible tile:
  `display: block` (the same value each frame), `transform: rotate(...)` and `background-color`
  (`__rustkit_style_write`, 6,000 calls per presented frame at 2.65 µs each, 15.9 ms). None of them
  moves a box after the first frame, yet the frame builds the whole box tree (the stage line shows 2
  renders per presented frame). Whether the same-value `display` write is what classes the frame as
  a layout change is the first thing to check. Path: `__rustkit_style_write` (`crates/rustkit-bindings/src/dom.rs`)
  -> `lay_out_document` (`crates/rustkit-engine/src/lib.rs`, `Stage::Build` timers) -> full
  `build_layout_tree`. Chrome restyles the written elements only (`UpdateLayoutTree` 1.0 ms for 1000),
  runs no layout (0.001 ms) for a colour change, and paints 1.7 ms. The paint-only style write check
  (`style_paint_check.rs`, STYLE-PAINT-CHECK) and the incremental restyle note
  (`docs/design/INCREMENTAL_RESTYLE.md`) are the existing pieces; the box tree is still rebuilt.
- **Canvas Arcs, Canvas Lines, Paths: CPU raster** (tiny-skia; 11.6 of 15.1 ms on Arcs, 4.7 of 9.2 on
  Lines, 2.7 of 6.4 on Paths). Since GPU canvas A0 the draw calls are recorded and replayed into the
  bitmap when the frame's display list asks for the canvas, so the raster now sits in the display
  list stage, not in script. Path: `crates/rustkit-canvas/src/raster.rs` (`Recorded::flush`) called
  from `crates/rustkit-engine/src/canvas_paint.rs` during the display list. The GPU replay exists
  (`crates/rustkit-renderer/src/canvas_gpu.rs`, GPU canvas A1, GPU-AA, GPU-GRADIENT) behind
  `HIWAVE_GPU_CANVAS=1`, **off by default**. Chrome records and rasterizes on the GPU: its
  renderer-side canvas cost is 0.06 ms of paint plus ~2 ms on the GPU process thread at 1000 arcs.
  The remaining script is JS (2.4 of 3.4 ms on Arcs): mostly `web_canvas.js` (11-17's probe put the shim
  at ~1.9 µs of Boa per canvas call vs ~0.25 µs of page code); host calls are now 0.1-0.4 µs each
  (11-17: `stroke` 7-22 µs, because it rasterized at the call).
- **Leaves: script, half JS, half host.** 12.6 ms per MotionMark frame at 1000: JS 5.9, host 6.7
  (`__rustkit_style_write` 3.1 µs per call, ~1.9 writes per leaf per tick). Build is 6 ms per presented
  frame. Chrome: 0.54 ms script. Path: the inline style write (`crates/rustkit-bindings/src/dom.rs`,
  the style declaration shim) and Boa.
- **Images: JavaScript.** JS is 32.3 of 32.8 ms of script per MotionMark frame at 100 images (96% of the frame):
  the page's per-pixel `getImageData`/`putImageData` loop in Boa. Host calls are 0.55 ms
  (`getImageData` 4.1 µs, `putImageData` 0.46 µs). At 1000 it hangs (1.39 s script turns, 2/2 runs).
  Chrome runs it in V8's optimizing JIT (6.3 ms script at 1000). No engine-side change reaches this.
- **Design: build + layout + unclaimed** (44.5 + 26.3 + 15.4 of 118.4 ms at 1000, two renders per
  presented frame). The text elements are re-laid out every frame although only their transforms
  change; 15.4 ms (13%) is still claimed by no stage (11-17 saw the same, 36-40% at 10-100; now 51% at
  100: 6.0 of 11.7 ms). Chrome: style 4.6, layout 0.001, paint 5.5. But the **score** is set by the
  ramp's long frames (section 1), not by this.
- **Suits: SVG pre-pass + display list** (9.7 + 7.2 of 29.0 ms at 1000). Every frame re-runs
  `cache_svg_paint_styles` / `cache_inline_svgs` (`Stage::Svg`, `crates/rustkit-engine/src/lib.rs`)
  over the suit shapes, then builds their display items. Chrome paints from cached display items
  (paint 0.85 ms, style 0.9 ms). #1992 (SVG-CUSTOM-PROPS-MEMO, open) targets part of the pre-pass.

## 4. Ranked work items

Estimates come from the model above (stage removed from the 100 and 1000 cells, refit, ratio to the
measured median score); "overall" is the geometric mean factor on today's 290. They multiply only
roughly (each is priced alone against today's frame). Size: S = one PR, M = a few PRs or a new
mechanism behind a flag, L = a subsystem.

| rank | item | subtests | estimated effect | how derived | size | depends on |
|---:|---|---|---|---|---|---|
| 1 | **Design and Multiply ramp long frames**: find and remove the 37-70 ms frames that follow an element-count change (element insert/remove -> next frame's full rebuild, text shaping, or a GC); make Design's score report its capability | Design, Multiply | Design 1 -> ~20 (the per-ramp median today) is **x1.45 overall (290 -> ~420)**; to the steady-state model (194) x1.93. Multiply 135 -> 424 (model) is x1.15 | Design: the nightly's bimodal history (Design 20-29 runs score 400-440); Multiply: model vs measured | M (diagnose first: a ramp probe with the frame stage line per frame around each complexity change) | none |
| 2 | **GPU canvas on by default** (`HIWAVE_GPU_CANVAS=1`, A1 exists) so the CPU raster leaves the frame | Arcs, Lines, Paths | Arcs x5.8, Lines x2.6, Paths x2.0: **x1.53 overall (to ~440)**, before the GPU replay's own cost | canvas raster stage set to 0 in the model | S-M (flip + whatever the flag's real-window and pixel gates find; GPU replay cost measured in mmgap-6b) | GPU canvas A1 correctness gates; mmgap-6b numbers |
| 3 | **No box-tree rebuild for style writes that move no box** (colour, transform, opacity): restyle the written elements, reuse the tree | Multiply, Design, Leaves | build -90%: Multiply x2.2, Design x1.8, Leaves x1.2: **x1.22 overall** | build stage x0.1 in the model | M-L (INCREMENTAL_RESTYLE PR 2-5 territory) | STYLE-PAINT-CHECK (on develop) |
| 4 | **Suits SVG pre-pass skipped when the SVG did not change** (memo across frames) | Suits | svg -> 0: Suits x1.63, **x1.07 overall** | svg stage 0 in the model | S-M | #1992 (part of it) |
| 5 | **Binding shims in Rust** (`web_canvas.js` and the inline style declaration wrappers) | Arcs, Lines, Paths, Leaves, Multiply | not priced directly (JS is not split page/shim); if canvas JS halves: ~x1.1 on the canvas subtests, x1.04 overall; host -50% (style write 2-3 µs -> ~1) adds x1.09 overall (Leaves x1.32) | JS x0.5 on canvas cells; host x0.5 | M | a page/shim split in the instrument (Limits) |
| 6 | **Design's unclaimed time** (15 ms per presented frame at 1000, 51% at 100): give it a stage, then remove | Design | other -> 0: Design x1.62 on its steady model, x1.06 overall *if* item 1 lets the score follow the steady frame | other stage 0 | S (instrument) + ? | item 1 |
| 7 | **Display list for SVG/DOM items reused across frames** | Suits, Design | display list (non-raster) -> 0: Suits x1.40, x1.06 overall | display-list stage 0 (raster kept) | M | item 4 |
| 8 | **Images 1000 hang** (1.4 s script turns; the run never presents) | Images | no score change at today's 48 (the ramp never reaches 1000); a stability item | - | S | - |
| - | **JS speed** (the JIT; paused by the owner's 12-15 direction) | Images, then Paths, Lines, Leaves | JS 2x: x1.27 overall (Images x2.1); JS 5x: x1.57 (Images x5.0) | JS stage x0.5 / x0.2 in the model | L | the owner's unpause |

**Where items 1-4 together would land** (applied in sequence to the model, Design at ~20): about
290 x 1.45 x 1.53 x 1.22 x 1.07 = ~840, 7% of Chrome. The rest of the gap is JS (next) and per-element
costs that stay 5-20x Chrome's even after these (host style writes, the residual build, Boa).

**Bound by JS execution speed.** With every stage but JS free and Boa as fast as today, the model's
ceiling per subtest (and as a share of Chrome): Images 48 (4%), Canvas Lines ~7,100 (6%), Paths
~8,200 (7%), Canvas Arcs ~9,000 (18%), Multiply ~2,900 (35%), Leaves ~3,100 (41%), Suits ~4,000 (62%);
Design ~2,300 (above Chrome's 1,300). Geometric mean, each capped at Chrome: **~2,400, about 20% of
Chrome's 12,068**. So with the JIT paused, at most ~8x of today's 42x gap is reachable; the other
~5x (about 43% of the gap in log terms) needs faster JavaScript, or less of it (the shims, item 5,
are counted on the JS side of this ceiling, so the true ceiling is somewhat higher). Images is the
one subtest where nothing but JS speed moves the score.

## 5. Ladybird

- **A published score exists, but not one to compare against.** TechAffiliate's alpha review
  (2026-11-25) ran MotionMark **1.3** once per browser on an Intel Core i3-6100: Ladybird 2026.47.7
  **222.16** (under WSL2, CPU painting), Chrome 158 504.10 and Firefox 160 764.28 (native Windows);
  per subtest Ladybird had Multiply 234, Arcs 515, Leaves 213, Paths 1,836, Lines 2,086, Images 18,
  Design 23, Suits 143. Different MotionMark version, a single run, a different OS layer for Ladybird
  than for the others, and no refresh-rate note; the author calls it exploratory
  (https://www.techaffiliate.in/blog/ladybird-browser-alpha-review). A second review (Starry Hope,
  Ladybird Alpha 2026.48.1, Intel N100) reports only that Chromium was "about three times faster" on
  MotionMark 1.3.1, no raw score (https://www.starryhope.com/linux/ladybird-omarchy/). Ladybird's
  project has published Speedometer progress but no MotionMark figure that this search found.
- **On aftermath, Ladybird is already built, not installed.** A Release build from source sits in the
  measurement area (`zg-measure/ladybird`, source `f50dd44de`, built 2026-12-04 with Apple clang 21,
  `build-receipt.json` beside it, 17 GB with its vcpkg and build trees; Homebrew tools it needed:
  autoconf, autoconf-archive, automake, ccache, cmake, nasm, ninja, pkgconf and others, listed in
  `brew-added.txt`). Census2x's job still records Ladybird as missing because nothing wires it in.
- **What a Ladybird MotionMark number would take:** no new build. `tools/stress/run.py` knows
  `hiwave`, `hiwave-headless` and `chrome` only; it needs a `ladybird` engine that starts the built
  app (or its WebDriver, `ladybird-driver`, which is built) on the local suite URL with the reporter,
  headed or headless (both need checking against the suite), headed taking the real-window lock and
  the 180 s idle rule; then N = 3 full runs in the serial queue like Chrome's. A newer Ladybird would
  be a CMake/ninja C++ build (vcpkg dependencies already cached in the build tree); it belongs in the
  lanes with a capped `ninja -j`, never beside a timed run, and its time on aftermath was not recorded
  in the 12-04 receipt. Not done here, as asked.

## Limits

- **HiWave is headless** (parity-capture's live loop, offscreen GPU). `render` is the CPU side of the
  commit and encode; present and GPU completion are not in these numbers, and neither is the real
  window's canvas upload. The nightly's headed MotionMark (288.0 on 12-16) tracks headless closely.
- **JS is not split into the page's code and our binding shims** (both run in Boa). The ceiling in
  section 4 counts shims as JS.
- **The canvas GPU replay cost is not measured yet** (item 2's estimate assumes it is small): the GPU
  canvas cells and a full suite with the flag (mmgap-6b) are queued behind batch gate 241; the first
  attempt ran beside CI and was discarded.
- **Ramp frames are not stage-split.** Sections 1 and 4 use the suite's own per-step frame lengths
  for the ramp; the stage line covers fixed complexity only. Item 1 starts with that instrument.
- **N is small**: 3 full runs per engine, 2 fixed runs per cell at 100 and 1000, 1 at 10. Run-to-run
  spread on the fixed cells is within a few percent (tables), and the full-suite Chrome spread is 0.7%.
- **Chrome's main-thread and other-thread columns are not comparable to HiWave's busy time one to
  one**: Chrome's GPU-process and compositor threads run beside its main thread (other-thread time is
  summed per frame in the tables' render row).

Records: `motionmark_gap.json` beside this file (every run's label, start, start load, binary sha1,
scores, stage split). Raw records and logs stay on aftermath (`gate-state/artifacts/mmgap`).

## Tables

Per cell: HiWave ms per presented frame (script, JS, host and canvas raster per rAF tick); Chrome ms
per frame (main-thread stages; "render" is its compositor, GPU-process and display threads summed).
Median, and (min-max) where N = 2.

### Multiply

**10 elements** (HiWave: N=1, status ok, presented frames read 431, ticks/presented frame 1.00; Chrome: N=1, status ok, frames 434)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 0.330 | 0.074 |
| of which JS per tick (Boa: page + binding shims) | 0.182 | - |
| of which host per tick (natives, raster included) | 0.150 | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 0.000 | - |
| style + box build (Chrome: style) | 2.431 | 0.129 |
| layout | 0.000 | 0.001 |
| display list / paint | 0.012 | 0.188 |
| svg pre-pass | 0.684 | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 0.075 | 1.303 |
| other (unclaimed; Chrome: main other) | 1.692 | 0.176 |
| **busy per presented frame** (Chrome: main thread) | **5.21** | **0.57** |
| frame interval (presented) | 16.7 | 16.7 |
| MotionMark frame length (suite) | 16.7 | 16.7 |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 9.54 / 16.7 | 0.89 |

**100 elements** (HiWave: N=2, status ok/ok, presented frames read 429/429, ticks/presented frame 1.00 (1.00-1.00); Chrome: N=2, status ok/ok, frames 434/434)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 1.990 (1.987-1.993) | 0.222 (0.222-0.222) |
| of which JS per tick (Boa: page + binding shims) | 0.918 (0.915-0.921) | - |
| of which host per tick (natives, raster included) | 1.071 (1.065-1.077) | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 0.000 (0.000-0.000) | - |
| style + box build (Chrome: style) | 2.265 (2.208-2.322) | 0.329 (0.324-0.334) |
| layout | 0.000 (0.000-0.000) | 0.001 (0.001-0.001) |
| display list / paint | 0.033 (0.033-0.033) | 0.558 (0.551-0.564) |
| svg pre-pass | 0.481 (0.454-0.507) | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 0.073 (0.068-0.078) | 1.434 (1.425-1.444) |
| other (unclaimed; Chrome: main other) | 1.476 (1.454-1.498) | 0.195 (0.189-0.201) |
| **busy per presented frame** (Chrome: main thread) | **6.48 (6.35-6.61)** | **1.31 (1.30-1.32)** |
| frame interval (presented) | 16.7 (16.7-16.7) | 16.7 (16.7-16.7) |
| MotionMark frame length (suite) | 16.7 (16.7-16.7) | 16.7 (16.7-16.7) |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 100.96 / 101.1 | 0.41 |

**1000 elements** (HiWave: N=2, status ok/ok, presented frames read 149/147, ticks/presented frame 1.98 (1.98-1.98); Chrome: N=2, status ok/ok, frames 614/614)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 14.077 (13.968-14.186) | 0.796 (0.784-0.808) |
| of which JS per tick (Boa: page + binding shims) | 6.006 (5.970-6.042) | - |
| of which host per tick (natives, raster included) | 8.078 (7.997-8.159) | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 0.000 (0.000-0.000) | - |
| style + box build (Chrome: style) | 38.127 (37.921-38.332) | 0.989 (0.981-0.997) |
| layout | 0.258 (0.247-0.268) | 0.001 (0.001-0.001) |
| display list / paint | 0.237 (0.236-0.239) | 1.725 (1.712-1.738) |
| svg pre-pass | 0.362 (0.359-0.366) | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 0.190 (0.187-0.193) | 1.644 (1.630-1.658) |
| other (unclaimed; Chrome: main other) | 1.808 (1.788-1.828) | 0.138 (0.135-0.141) |
| **busy per presented frame** (Chrome: main thread) | **68.86 (68.42-69.30)** | **3.73 (3.70-3.76)** |
| frame interval (presented) | 68.9 (68.4-69.3) | 16.7 (16.7-16.7) |
| MotionMark frame length (suite) | 34.8 (34.5-35.0) | 16.7 (16.7-16.7) |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 1148.75 / 1150.0 | 2.29 |

### Canvas Arcs

**10 elements** (HiWave: N=1, status ok, presented frames read 432, ticks/presented frame 0.99; Chrome: N=1, status ok, frames 434)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 0.316 | 0.052 |
| of which JS per tick (Boa: page + binding shims) | 0.259 | - |
| of which host per tick (natives, raster included) | 0.056 | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 0.557 | - |
| style + box build (Chrome: style) | 0.000 | 0.010 |
| layout | 0.000 | 0.001 |
| display list / paint | 0.581 | 0.072 |
| svg pre-pass | 0.000 | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 0.002 | 1.078 |
| other (unclaimed; Chrome: main other) | 0.203 | 0.222 |
| **busy per presented frame** (Chrome: main thread) | **1.10** | **0.36** |
| frame interval (presented) | 16.6 | 16.7 |
| MotionMark frame length (suite) | 16.7 | 16.7 |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 0.81 / 16.7 | 0.20 |

**100 elements** (HiWave: N=2, status ok/ok, presented frames read 432/432, ticks/presented frame 0.99 (0.99-1.00); Chrome: N=2, status ok/ok, frames 434/434)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 1.102 (1.087-1.118) | 0.088 (0.085-0.092) |
| of which JS per tick (Boa: page + binding shims) | 0.821 (0.804-0.838) | - |
| of which host per tick (natives, raster included) | 0.281 (0.278-0.284) | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 2.928 (2.902-2.954) | - |
| style + box build (Chrome: style) | 0.000 (0.000-0.000) | 0.009 (0.009-0.009) |
| layout | 0.000 (0.000-0.000) | 0.001 (0.001-0.001) |
| display list / paint | 2.981 (2.953-3.010) | 0.067 (0.063-0.070) |
| svg pre-pass | 0.000 (0.000-0.000) | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 0.002 (0.002-0.002) | 1.193 (1.156-1.230) |
| other (unclaimed; Chrome: main other) | 0.183 (0.182-0.184) | 0.217 (0.203-0.231) |
| **busy per presented frame** (Chrome: main thread) | **4.32 (4.28-4.36)** | **0.39 (0.36-0.41)** |
| frame interval (presented) | 16.6 (16.6-16.6) | 16.7 (16.7-16.7) |
| MotionMark frame length (suite) | 16.7 (16.7-16.7) | 16.7 (16.7-16.7) |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 6.25 / 16.6 | 0.15 |

**1000 elements** (HiWave: N=2, status ok/ok, presented frames read 595/594, ticks/presented frame 0.99 (0.99-0.99); Chrome: N=2, status ok/ok, frames 614/614)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 3.359 (3.353-3.365) | 0.462 (0.451-0.472) |
| of which JS per tick (Boa: page + binding shims) | 2.427 (2.427-2.428) | - |
| of which host per tick (natives, raster included) | 0.930 (0.923-0.938) | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 11.579 (11.563-11.596) | - |
| style + box build (Chrome: style) | 0.000 (0.000-0.000) | 0.009 (0.008-0.009) |
| layout | 0.000 (0.000-0.000) | 0.001 (0.001-0.001) |
| display list / paint | 11.671 (11.654-11.687) | 0.061 (0.059-0.063) |
| svg pre-pass | 0.000 (0.000-0.000) | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 0.001 (0.001-0.001) | 2.263 (2.223-2.303) |
| other (unclaimed; Chrome: main other) | 0.082 (0.082-0.082) | 0.281 (0.275-0.287) |
| **busy per presented frame** (Chrome: main thread) | **15.10 (15.08-15.12)** | **0.81 (0.79-0.83)** |
| frame interval (presented) | 16.6 (16.6-16.6) | 16.7 (16.7-16.7) |
| MotionMark frame length (suite) | 16.9 (16.9-16.9) | 16.7 (16.7-16.7) |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 63.76 / 63.8 | 0.35 |

### Leaves

**10 elements** (HiWave: N=1, status ok, presented frames read 434, ticks/presented frame 0.99; Chrome: N=1, status ok, frames 434)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 0.656 | 0.094 |
| of which JS per tick (Boa: page + binding shims) | 0.402 | - |
| of which host per tick (natives, raster included) | 0.263 | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 0.000 | - |
| style + box build (Chrome: style) | 0.406 | 0.088 |
| layout | 0.014 | 0.002 |
| display list / paint | 0.044 | 0.179 |
| svg pre-pass | 0.009 | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 0.217 | 1.689 |
| other (unclaimed; Chrome: main other) | 0.427 | 0.204 |
| **busy per presented frame** (Chrome: main thread) | **1.81** | **0.58** |
| frame interval (presented) | 16.5 | 16.7 |
| MotionMark frame length (suite) | 16.7 | 16.7 |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 6.17 / 16.6 | 0.75 |

**100 elements** (HiWave: N=2, status ok/ok, presented frames read 433/433, ticks/presented frame 1.00 (1.00-1.00); Chrome: N=2, status ok/ok, frames 434/434)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 2.766 (2.748-2.784) | 0.235 (0.230-0.240) |
| of which JS per tick (Boa: page + binding shims) | 1.377 (1.364-1.389) | - |
| of which host per tick (natives, raster included) | 1.390 (1.384-1.397) | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 0.000 (0.000-0.000) | - |
| style + box build (Chrome: style) | 1.151 (1.144-1.157) | 0.249 (0.248-0.251) |
| layout | 0.023 (0.023-0.023) | 0.015 (0.015-0.016) |
| display list / paint | 0.146 (0.146-0.147) | 1.607 (1.589-1.626) |
| svg pre-pass | 0.004 (0.004-0.004) | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 0.100 (0.097-0.102) | 1.840 (1.802-1.878) |
| other (unclaimed; Chrome: main other) | 0.398 (0.396-0.400) | 0.312 (0.307-0.318) |
| **busy per presented frame** (Chrome: main thread) | **4.59 (4.56-4.63)** | **2.45 (2.41-2.48)** |
| frame interval (presented) | 16.6 (16.6-16.6) | 16.7 (16.7-16.7) |
| MotionMark frame length (suite) | 16.7 (16.7-16.7) | 16.7 (16.7-16.7) |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 86.42 / 86.4 | 0.93 |

**1000 elements** (HiWave: N=2, status ok/ok, presented frames read 335/318, ticks/presented frame 1.93 (1.91-1.95); Chrome: N=2, status ok/ok, frames 614/614)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 12.626 (12.584-12.667) | 0.540 (0.510-0.571) |
| of which JS per tick (Boa: page + binding shims) | 5.889 (5.845-5.934) | - |
| of which host per tick (natives, raster included) | 6.732 (6.730-6.735) | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 0.000 (0.000-0.000) | - |
| style + box build (Chrome: style) | 6.015 (5.918-6.112) | 0.607 (0.549-0.664) |
| layout | 0.098 (0.097-0.098) | 0.019 (0.017-0.021) |
| display list / paint | 0.615 (0.606-0.624) | 1.042 (0.953-1.131) |
| svg pre-pass | 0.015 (0.015-0.015) | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 0.227 (0.223-0.231) | 2.595 (2.373-2.817) |
| other (unclaimed; Chrome: main other) | 1.262 (1.236-1.288) | 0.524 (0.475-0.574) |
| **busy per presented frame** (Chrome: main thread) | **32.59 (32.32-32.87)** | **2.75 (2.54-2.96)** |
| frame interval (presented) | 32.6 (32.3-32.9) | 16.7 (16.7-16.7) |
| MotionMark frame length (suite) | 16.9 (16.9-16.9) | 16.7 (16.7-16.7) |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 922.79 / 923.3 | 2.61 |

### Paths

**10 elements** (HiWave: N=1, status ok, presented frames read 432, ticks/presented frame 1.00; Chrome: N=1, status ok, frames 434)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 0.297 | 0.057 |
| of which JS per tick (Boa: page + binding shims) | 0.254 | - |
| of which host per tick (natives, raster included) | 0.043 | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 0.088 | - |
| style + box build (Chrome: style) | 0.000 | 0.010 |
| layout | 0.000 | 0.001 |
| display list / paint | 0.113 | 0.080 |
| svg pre-pass | 0.000 | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 0.002 | 1.113 |
| other (unclaimed; Chrome: main other) | 0.203 | 0.245 |
| **busy per presented frame** (Chrome: main thread) | **0.61** | **0.40** |
| frame interval (presented) | 16.7 | 16.7 |
| MotionMark frame length (suite) | 16.7 | 16.7 |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 2.25 / 16.6 | 0.12 |

**100 elements** (HiWave: N=2, status ok/ok, presented frames read 432/432, ticks/presented frame 1.01 (1.00-1.01); Chrome: N=2, status ok/ok, frames 434/434)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 1.268 (1.266-1.270) | 0.073 (0.070-0.075) |
| of which JS per tick (Boa: page + binding shims) | 1.008 (1.008-1.008) | - |
| of which host per tick (natives, raster included) | 0.258 (0.258-0.258) | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 0.759 (0.759-0.759) | - |
| style + box build (Chrome: style) | 0.000 (0.000-0.000) | 0.009 (0.009-0.009) |
| layout | 0.000 (0.000-0.000) | 0.001 (0.001-0.001) |
| display list / paint | 0.801 (0.795-0.807) | 0.068 (0.065-0.070) |
| svg pre-pass | 0.000 (0.000-0.000) | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 0.002 (0.002-0.002) | 1.117 (1.089-1.144) |
| other (unclaimed; Chrome: main other) | 0.200 (0.194-0.205) | 0.221 (0.214-0.227) |
| **busy per presented frame** (Chrome: main thread) | **2.28 (2.28-2.29)** | **0.37 (0.36-0.38)** |
| frame interval (presented) | 16.8 (16.7-16.9) | 16.7 (16.7-16.7) |
| MotionMark frame length (suite) | 16.7 (16.7-16.7) | 16.7 (16.7-16.7) |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 1.59 / 16.7 | 0.16 |

**1000 elements** (HiWave: N=2, status ok/ok, presented frames read 609/609, ticks/presented frame 1.00 (1.00-1.00); Chrome: N=2, status ok/ok, frames 614/614)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 3.527 (3.521-3.534) | 0.298 (0.285-0.311) |
| of which JS per tick (Boa: page + binding shims) | 2.740 (2.732-2.748) | - |
| of which host per tick (natives, raster included) | 0.790 (0.790-0.791) | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 2.718 (2.689-2.746) | - |
| style + box build (Chrome: style) | 0.000 (0.000-0.000) | 0.010 (0.009-0.011) |
| layout | 0.000 (0.000-0.000) | 0.002 (0.001-0.002) |
| display list / paint | 2.780 (2.752-2.808) | 0.073 (0.062-0.084) |
| svg pre-pass | 0.000 (0.000-0.000) | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 0.001 (0.001-0.001) | 1.720 (1.577-1.862) |
| other (unclaimed; Chrome: main other) | 0.081 (0.079-0.082) | 0.302 (0.269-0.335) |
| **busy per presented frame** (Chrome: main thread) | **6.39 (6.36-6.43)** | **0.68 (0.62-0.75)** |
| frame interval (presented) | 16.7 (16.7-16.7) | 16.7 (16.7-16.7) |
| MotionMark frame length (suite) | 16.7 (16.7-16.7) | 16.7 (16.7-16.7) |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 12.24 / 16.7 | 0.27 |

### Canvas Lines

**10 elements** (HiWave: N=1, status ok, presented frames read 432, ticks/presented frame 0.99; Chrome: N=1, status ok, frames 433)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 0.546 | 0.075 |
| of which JS per tick (Boa: page + binding shims) | 0.431 | - |
| of which host per tick (natives, raster included) | 0.116 | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 0.684 | - |
| style + box build (Chrome: style) | 0.000 | 0.010 |
| layout | 0.000 | 0.001 |
| display list / paint | 0.712 | 0.076 |
| svg pre-pass | 0.000 | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 0.002 | 1.189 |
| other (unclaimed; Chrome: main other) | 0.199 | 0.242 |
| **busy per presented frame** (Chrome: main thread) | **1.46** | **0.41** |
| frame interval (presented) | 16.6 | 16.7 |
| MotionMark frame length (suite) | 16.7 | 16.7 |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 1.02 / 16.7 | 0.12 |

**100 elements** (HiWave: N=2, status ok/ok, presented frames read 432/432, ticks/presented frame 0.99 (0.98-0.99); Chrome: N=2, status ok/ok, frames 434/434)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 1.760 (1.681-1.841) | 0.115 (0.109-0.122) |
| of which JS per tick (Boa: page + binding shims) | 1.364 (1.296-1.433) | - |
| of which host per tick (natives, raster included) | 0.404 (0.386-0.423) | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 1.377 (1.340-1.415) | - |
| style + box build (Chrome: style) | 0.000 (0.000-0.000) | 0.009 (0.009-0.010) |
| layout | 0.000 (0.000-0.000) | 0.001 (0.001-0.001) |
| display list / paint | 1.418 (1.383-1.454) | 0.072 (0.065-0.078) |
| svg pre-pass | 0.000 (0.000-0.000) | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 0.002 (0.002-0.002) | 1.214 (1.152-1.276) |
| other (unclaimed; Chrome: main other) | 0.195 (0.185-0.205) | 0.233 (0.218-0.249) |
| **busy per presented frame** (Chrome: main thread) | **3.49 (3.42-3.56)** | **0.43 (0.41-0.46)** |
| frame interval (presented) | 16.5 (16.4-16.5) | 16.7 (16.7-16.7) |
| MotionMark frame length (suite) | 16.7 (16.7-16.7) | 16.7 (16.7-16.7) |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 2.91 / 16.7 | 0.12 |

**1000 elements** (HiWave: N=2, status ok/ok, presented frames read 609/609, ticks/presented frame 1.00 (1.00-1.00); Chrome: N=2, status ok/ok, frames 614/614)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 4.362 (4.355-4.369) | 0.566 (0.563-0.569) |
| of which JS per tick (Boa: page + binding shims) | 3.330 (3.326-3.334) | - |
| of which host per tick (natives, raster included) | 1.031 (1.029-1.033) | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 4.719 (4.706-4.731) | - |
| style + box build (Chrome: style) | 0.000 (0.000-0.000) | 0.009 (0.009-0.009) |
| layout | 0.000 (0.000-0.000) | 0.001 (0.001-0.001) |
| display list / paint | 4.799 (4.789-4.809) | 0.064 (0.063-0.064) |
| svg pre-pass | 0.000 (0.000-0.000) | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 0.000 (0.000-0.000) | 1.625 (1.621-1.629) |
| other (unclaimed; Chrome: main other) | 0.074 (0.074-0.075) | 0.260 (0.258-0.262) |
| **busy per presented frame** (Chrome: main thread) | **9.24 (9.22-9.25)** | **0.90 (0.90-0.90)** |
| frame interval (presented) | 16.6 (16.6-16.6) | 16.7 (16.7-16.7) |
| MotionMark frame length (suite) | 16.7 (16.7-16.7) | 16.7 (16.7-16.7) |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 41.08 / 41.1 | 0.41 |

### Images

**10 elements** (HiWave: N=1, status ok, presented frames read 434, ticks/presented frame 1.00; Chrome: N=1, status ok, frames 434)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 5.456 | 0.296 |
| of which JS per tick (Boa: page + binding shims) | 5.402 | - |
| of which host per tick (natives, raster included) | 0.050 | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 0.043 | - |
| style + box build (Chrome: style) | 0.000 | 0.009 |
| layout | 0.000 | 0.002 |
| display list / paint | 0.057 | 0.107 |
| svg pre-pass | 0.000 | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 0.001 | 1.247 |
| other (unclaimed; Chrome: main other) | 0.086 | 0.477 |
| **busy per presented frame** (Chrome: main thread) | **5.68** | **0.90** |
| frame interval (presented) | 16.7 | 16.7 |
| MotionMark frame length (suite) | 16.7 | 16.7 |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 9.31 / 16.7 | 0.34 |

**100 elements** (HiWave: N=2, status ok/ok, presented frames read 108/108, ticks/presented frame 1.89 (1.86-1.91); Chrome: N=2, status ok/ok, frames 433/431)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 32.798 (32.633-32.964) | 1.325 (1.288-1.361) |
| of which JS per tick (Boa: page + binding shims) | 32.283 (32.110-32.455) | - |
| of which host per tick (natives, raster included) | 0.550 (0.539-0.561) | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 0.343 (0.340-0.347) | - |
| style + box build (Chrome: style) | 0.215 (0.214-0.215) | 0.039 (0.035-0.042) |
| layout | 0.013 (0.013-0.013) | 0.009 (0.008-0.009) |
| display list / paint | 0.366 (0.365-0.367) | 0.322 (0.306-0.337) |
| svg pre-pass | 0.003 (0.003-0.003) | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 1.129 (1.127-1.131) | 2.932 (2.834-3.030) |
| other (unclaimed; Chrome: main other) | 0.106 (0.105-0.106) | 1.642 (1.596-1.688) |
| **busy per presented frame** (Chrome: main thread) | **63.25 (62.26-64.23)** | **3.35 (3.24-3.46)** |
| frame interval (presented) | 63.0 (62.2-63.8) | 16.7 (16.7-16.7) |
| MotionMark frame length (suite) | 33.4 (33.4-33.4) | 16.7 (16.7-16.7) |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 128.01 / 128.1 | 2.63 |

**1000 elements** (HiWave: N=2, status hung/hung, presented frames read 9/9, ticks/presented frame -; Chrome: N=2, status ok/ok, frames 231/231)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | - | 6.322 (6.205-6.438) |
| of which JS per tick (Boa: page + binding shims) | - | - |
| of which host per tick (natives, raster included) | - | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | - | - |
| style + box build (Chrome: style) | 0.000 (0.000-0.000) | 0.083 (0.080-0.086) |
| layout | 0.000 (0.000-0.000) | 0.012 (0.012-0.012) |
| display list / paint | 4.214 (4.097-4.331) | 1.583 (1.581-1.586) |
| svg pre-pass | 0.000 (0.000-0.000) | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 0.037 (0.036-0.038) | 10.788 (10.777-10.798) |
| other (unclaimed; Chrome: main other) | 0.334 (0.319-0.348) | 7.508 (7.504-7.511) |
| **busy per presented frame** (Chrome: main thread) | **1391.63 (1390.49-1392.77)** | **15.69 (15.49-15.89)** |
| frame interval (presented) | 1444.9 (1444.0-1445.8) | 16.7 (16.7-16.7) |
| MotionMark frame length (suite) | - | 16.8 (16.7-16.8) |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 231.22 / - | 22.94 |

### Design

**10 elements** (HiWave: N=1, status ok, presented frames read 432, ticks/presented frame 0.99; Chrome: N=1, status ok, frames 434)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 0.488 | 0.083 |
| of which JS per tick (Boa: page + binding shims) | 0.369 | - |
| of which host per tick (natives, raster included) | 0.114 | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 0.000 | - |
| style + box build (Chrome: style) | 1.159 | 0.287 |
| layout | 0.000 | 0.002 |
| display list / paint | 0.140 | 0.409 |
| svg pre-pass | 0.031 | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 0.206 | 1.955 |
| other (unclaimed; Chrome: main other) | 1.273 | 0.206 |
| **busy per presented frame** (Chrome: main thread) | **3.40** | **0.98** |
| frame interval (presented) | 16.6 | 16.7 |
| MotionMark frame length (suite) | 16.7 | 16.7 |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 6.27 / 16.6 | 0.28 |

**100 elements** (HiWave: N=2, status ok/ok, presented frames read 432/432, ticks/presented frame 1.00 (0.99-1.00); Chrome: N=2, status ok/ok, frames 434/434)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 1.214 (1.211-1.218) | 0.130 (0.105-0.154) |
| of which JS per tick (Boa: page + binding shims) | 0.836 (0.823-0.849) | - |
| of which host per tick (natives, raster included) | 0.387 (0.387-0.388) | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 0.000 (0.000-0.000) | - |
| style + box build (Chrome: style) | 3.881 (3.859-3.902) | 1.085 (1.024-1.145) |
| layout | 0.000 (0.000-0.000) | 0.001 (0.001-0.001) |
| display list / paint | 0.396 (0.392-0.399) | 1.233 (1.149-1.317) |
| svg pre-pass | 0.102 (0.100-0.103) | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 0.163 (0.162-0.164) | 2.583 (2.400-2.765) |
| other (unclaimed; Chrome: main other) | 5.971 (5.966-5.976) | 0.149 (0.130-0.168) |
| **busy per presented frame** (Chrome: main thread) | **11.71 (11.68-11.73)** | **2.58 (2.44-2.73)** |
| frame interval (presented) | 16.6 (16.6-16.6) | 16.7 (16.7-16.7) |
| MotionMark frame length (suite) | 16.7 (16.7-16.7) | 16.7 (16.7-16.7) |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 84.99 / 84.9 | 1.88 |

**1000 elements** (HiWave: N=2, status ok/ok, presented frames read 87/90, ticks/presented frame 2.00 (2.00-2.00); Chrome: N=2, status ok/ok, frames 613/612)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 11.586 (11.516-11.656) | 0.392 (0.386-0.397) |
| of which JS per tick (Boa: page + binding shims) | 7.221 (7.158-7.284) | - |
| of which host per tick (natives, raster included) | 4.356 (4.356-4.356) | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 0.000 (0.000-0.000) | - |
| style + box build (Chrome: style) | 44.507 (44.054-44.959) | 4.629 (4.598-4.660) |
| layout | 26.288 (25.684-26.892) | 0.001 (0.001-0.001) |
| display list / paint | 6.150 (6.101-6.199) | 5.458 (5.449-5.466) |
| svg pre-pass | 1.562 (1.556-1.567) | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 1.189 (1.134-1.244) | 7.542 (7.443-7.641) |
| other (unclaimed; Chrome: main other) | 15.420 (14.380-16.460) | 0.143 (0.143-0.143) |
| **busy per presented frame** (Chrome: main thread) | **118.41 (116.37-120.45)** | **10.67 (10.63-10.70)** |
| frame interval (presented) | 118.4 (116.4-120.5) | 16.7 (16.7-16.7) |
| MotionMark frame length (suite) | 59.1 (58.2-60.1) | 16.7 (16.7-16.7) |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 688.37 / 688.1 | 17.33 |

### Suits

**10 elements** (HiWave: N=1, status ok, presented frames read 360, ticks/presented frame 1.00; Chrome: N=1, status ok, frames 434)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 0.388 | 0.093 |
| of which JS per tick (Boa: page + binding shims) | 0.341 | - |
| of which host per tick (natives, raster included) | 0.046 | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 0.000 | - |
| style + box build (Chrome: style) | 0.179 | 0.098 |
| layout | 0.010 | 0.014 |
| display list / paint | 0.335 | 0.169 |
| svg pre-pass | 0.406 | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 0.252 | 1.611 |
| other (unclaimed; Chrome: main other) | 0.385 | 0.215 |
| **busy per presented frame** (Chrome: main thread) | **1.97** | **0.59** |
| frame interval (presented) | 16.6 | 16.7 |
| MotionMark frame length (suite) | 16.7 | 16.7 |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 6.89 / 16.7 | 0.31 |

**100 elements** (HiWave: N=2, status ok/ok, presented frames read 360/360, ticks/presented frame 1.00 (1.00-1.00); Chrome: N=2, status ok/ok, frames 434/434)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 1.083 (1.078-1.089) | 0.336 (0.309-0.362) |
| of which JS per tick (Boa: page + binding shims) | 0.900 (0.893-0.907) | - |
| of which host per tick (natives, raster included) | 0.184 (0.183-0.185) | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 0.000 (0.000-0.000) | - |
| style + box build (Chrome: style) | 0.085 (0.085-0.085) | 0.343 (0.327-0.360) |
| layout | 0.003 (0.003-0.003) | 0.017 (0.016-0.018) |
| display list / paint | 1.427 (1.419-1.435) | 1.450 (1.389-1.510) |
| svg pre-pass | 1.462 (1.461-1.462) | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 0.300 (0.291-0.309) | 1.812 (1.715-1.910) |
| other (unclaimed; Chrome: main other) | 0.250 (0.250-0.250) | 0.228 (0.220-0.237) |
| **busy per presented frame** (Chrome: main thread) | **4.64 (4.62-4.65)** | **2.40 (2.30-2.50)** |
| frame interval (presented) | 16.6 (16.6-16.6) | 16.7 (16.7-16.7) |
| MotionMark frame length (suite) | 16.7 (16.7-16.7) | 16.7 (16.7-16.7) |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 64.38 / 64.3 | 0.91 |

**1000 elements** (HiWave: N=2, status ok/ok, presented frames read 324/318, ticks/presented frame 1.71 (1.70-1.71); Chrome: N=2, status ok/ok, frames 614/613)

| stage | HiWave ms/frame | Chrome ms/frame |
|---|---:|---:|
| script per rAF tick (HiWave: JS + host) | 5.633 (5.628-5.638) | 0.765 (0.755-0.774) |
| of which JS per tick (Boa: page + binding shims) | 4.520 (4.519-4.522) | - |
| of which host per tick (natives, raster included) | 1.118 (1.109-1.127) | - |
| canvas raster per tick (tiny-skia; runs inside the display list stage, deferred raster) | 0.000 (0.000-0.000) | - |
| style + box build (Chrome: style) | 0.122 (0.122-0.123) | 0.896 (0.888-0.904) |
| layout | 0.004 (0.004-0.004) | 0.020 (0.020-0.020) |
| display list / paint | 7.152 (7.135-7.168) | 0.849 (0.844-0.853) |
| svg pre-pass | 9.694 (9.621-9.767) | - |
| render (HiWave: commit + encode, CPU side; Chrome: other threads) | 1.511 (1.472-1.550) | 2.540 (2.529-2.551) |
| other (unclaimed; Chrome: main other) | 0.867 (0.852-0.882) | 0.181 (0.180-0.182) |
| **busy per presented frame** (Chrome: main thread) | **28.95 (28.77-29.13)** | **2.73 (2.70-2.76)** |
| frame interval (presented) | 29.0 (28.8-29.1) | 16.7 (16.7-16.7) |
| MotionMark frame length (suite) | 17.0 (16.9-17.0) | 16.7 (16.7-16.7) |
| 11-17 (MacBook): HiWave busy / interval; Chrome main busy | 18751.06 / - | 3.11 |
