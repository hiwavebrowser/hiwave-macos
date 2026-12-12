# A2: one in-order draw path for gradients (plan, no code)

SCROLL-LAG-2 A2. Follows A1 (#1869, culling) and the investigation in #1865
(`docs/diagnostics/2026-12-10/SCROLL_REPAINTS.md`). This doc is the plan. Code
comes after the coordinator approves it.

## The problem

The CPU draws every gradient as solid quads (`draw_linear_gradient`,
`draw_radial_gradient` and `draw_conic_gradient` in `rustkit-renderer/src/lib.rs`):

- An axis-aligned linear gradient with no radius is drawn as one strip per pixel,
  limited to the viewport.
- Every other gradient (diagonal, rounded, radial, conic) is drawn as one quad per
  cell. A cell is 1 px until the area passes 100,000 px. Above that the cell grows
  to `ceil(sqrt(area / 100k))` px.

On every frame these quads are regenerated, uploaded and rasterised. The table shows
quads per scroll step:

| page | gradient quads on develop | after A1 | what is left |
|---|---|---|---|
| yahoo | 46.6k of 69k (12 gradients) | 32k of 66.8k (1 gradient, on screen) | A2 |
| autotrader | 54.6k of 102k (1 radial) | 9.1k of 19.6k | A2 |
| built-in feed | 13.4M of 13.8M | 448k of 434k\* | A2 |

\* Gradient quads are counted before clipping drops the cells that fall outside
`PushClipRounded` boxes, which is why this number can exceed the frame total.

## What went wrong last time (4c1fc4476 and the January GPU path)

This history is the list of failure modes the design must rule out:

1. **Queued gradients never drawn.** `draw_*_gradient` pushed to
   `gradient_queue`, `radial_gradient_queue` and `conic_gradient_queue` when
   `gpu_gradients_enabled` was set, but nothing drained them. `render_linear_gradient_gpu`
   has zero callers. With `RUSTKIT_GPU_GRADIENTS=1`, every gradient vanished, measured as
   8.5% of pixels on `websuite/gradient-backgrounds`.
2. **Only one route drew inline.** Only the top-level branch of
   `execute_with_gpu_gradients` drew gradients in place. A gradient reached any other
   way, such as inside a backdrop-filter or other layer, was lost.
3. **Z-order.** A gradient drawn by a separate pass landed over the children that
   paint after it. The fix at the time was to flush all batched content before each
   gradient (`flush_batches_for_gradient`), which costs one flush per gradient.
4. **Different pixels from the CPU path.** The GPU output did not match the CPU
   output: diff against Chrome was 19.67% on backgrounds versus 18.88% for the CPU
   path. The cause was the per-pixel math being reimplemented in WGSL.

## Design: a gradient is a textured quad in the image stream

Each gradient command is **baked once** into a small RGBA texture. The bake uses the
same per-pixel function the CPU path uses today. The gradient is then drawn exactly
the way an `Image` command is drawn:

- `textured_pieces`, then `push_image_quad`, into the image batch at the command's
  position in the list.

There is no queue and no separate pass. Every execute route (top level, opacity
layers, filter and backdrop-filter layers, clip masks) reaches the same
`draw_*_gradient` call it reaches today. That call now emits one textured quad
instead of N solid quads.

### Why this rules out each failure

1. **No queue.** The quad is pushed into the batch that is being built, at the
   command's position. A test counts textured gradient quads and asserts there is at
   least one per gradient command, on every route.
2. **One route.** The change is inside `draw_*_gradient`, so every caller gets it.
   The dead GPU path is deleted first (see A2a), so no second route can exist.
3. **Z-order by construction.** Image quads already take part in paint-order
   flushes. A later colour, image or text over a batched image is caught by
   `probe_occludes_batched` (the `Batch::Image` grid), and the batch is flushed.
   Gradients inherit that ordering. There is no flush per gradient.
   - Cost: a page with gradients interleaved with overlapping solid colours flushes
     where it did not before. Solid colours draw before images within one flush.
   - The probe's `batch_flushes` counter measures this. It is part of the gate.
4. **Same pixels as the CPU path.** The texel values come from the CPU path's own
   per-pixel code: the t-projection, `interpolate_color_f32`, and coverage from
   `point_in_rounded_rect`. That code moves into a bake function. No WGSL gradient
   math is involved.

### Texture size: the CPU path's own grid, the whole rect

The texture size is the CPU path's own grid, so nearest sampling reproduces the CPU
cells:

| case | texture | texels |
|---|---|---|
| axis-aligned linear, no radius | `N x 1` or `1 x N`, one texel per strip | the strip count over the **whole rect** |
| any other gradient | `cols x rows` of the CPU cell grid | at most ~100k (400 KB RGBA8) |

- **The bake never depends on the scroll offset.**
  - Today the strip path draws only the strips inside the viewport
    (`visible_strip_range`), and the cell path only the cells inside it
    (`visible_cell_range`). The bake does not copy either clamp: it covers the whole
    rect.
  - Otherwise the texture would change with every scroll step (a cache miss per
    step). With the offset left out of the key, a hit would return the wrong strips.
  - A 1-D bake costs at most the rect's length x 4 bytes.
- **Tiling under `max_texture_dimension_2d` (8192), for every kind.**
  - Strips longer than 8192 are split into several textures and quads along the
    axis.
  - The 2-D grid is split too. Its texel count is bounded (~100k), but not its
    width. A long, thin diagonal or rounded gradient (1 px tall over a 200k px²
    area gives 2 px cells, about 100k columns) is cut into tiles of at most 8192
    texels a side, each drawn as its own quad. The tiles cover the whole rect.
- **Coverage.** Rounded-corner coverage is baked into the texel alpha (straight
  alpha, as the image pipeline expects: `IMAGE_BLEND`), so a rounded gradient needs
  no rounded clip of its own.
- **Clips and transforms.** These come from `textured_pieces`, the same code that
  clips images today: rect clips, rounded clips and rotated clips.
- **Repeating gradients.** The period is already folded into each texel's `t`, the
  same as on the CPU path.
- **Sampler.** Nearest filtering at 1:1. Under a scale transform the CPU path also
  draws blocky cells; linear filtering there is a later improvement, measured
  against Chrome.

### Cache

- **Shape of the cache.** `GradientCache` is keyed like `shadow_blur::MeshKey`:
  kind, size, angle, center and shape, radius, repeating, and the stops. Position is
  not part of the key, because the bake is relative to the rect origin. That is the
  lesson from #1869's shadow mesh.
- **Quantised key.** Raw f32 values from an interpolating transition would give a
  new key every frame, even when the pixels are the same. The key quantises to the
  values the bake can actually show:
  - lengths to 1/64 px, as `MeshKey` does;
  - stop positions to 1/1024 of the gradient line;
  - stop colours to 8 bits per channel, and alpha to 1/255.
- **Eviction.** An LRU with a byte cap, like the clip-mask cache (64 MB). A 2-D
  bake is about 400 KB at most, so the cap holds about 160 full-size bakes.
- **Device pixel ratio.** The bake is in CSS px and the key has no device scale, as
  the CPU cells are today. Moving the window to a display with another DPR changes
  only the transform: the bake is reused and sampled nearest. When device-px baking
  arrives (out of scope), the key gains the scale.
- **Page zoom is layout, not a transform.**
  - The browser's zoom command runs `document.body.style.zoom = 'N%'` (the zoom
    handlers in `hiwave-app` `main.rs`).
  - The engine sizes from `bounds` only. The `scale` passed to `PageCmd::Resize` is
    marked reserved and is not read.
  - So a zoom changes the laid-out rect sizes, and with them the keys. Zoomed
    gradients bake again once, and the old entries age out of the LRU.
  - If zoom ever becomes a transform, nothing re-bakes and the old bakes are sampled
    scaled.

### Churn: live resize and animated gradients

A gradient whose key changes on consecutive frames would otherwise:
- bake every frame;
- fill the LRU with entries used once, evicting stable ones;
- once past the budget below, draw coarse for as long as it keeps changing.

The design handles this as follows:

- **Detecting churn.** The renderer remembers each gradient command's key from the
  previous frame, by its slot in the list. A slot whose key changed last frame and
  changes again is churning.
- **Live resize (only the size changed, not the stops).**
  - The renderer keeps drawing the slot's previous bake, scaled to the new rect,
    until the size has held for 2 consecutive frames. Only then does it bake the new
    size into the LRU.
  - During a drag the gradient is briefly stretched by at most the drag delta.
  - The content thread already lays out once per turn, however many sizes a drag
    delivered (H9), so this works per turn, not per OS event.
- **Animated gradients (stops, angle or center changing).**
  - These bake every frame, at full detail, into a texture reused from a small pool
    kept outside the LRU (one per size class), so they never evict static bakes.
  - This keeps today's quality, since the CPU path draws them fine every frame.
  - The common animations do not churn at all. Shimmer and skeleton loaders move
    `background-position`, and the key holds no position.

### Bake budget and the frame log

- **Per-frame cap.**
  - First-time bakes of static gradients share a per-frame budget, counted in texels
    baked, like `MeshCache`'s vertex budget.
  - A page that scrolls several large uncached gradients into view at once bakes
    what fits. The rest draw at a coarser cell size this frame and bake fine on the
    next frames.
  - They never fall back to the old quad path, so there is still only one path.
  - Churning gradients (above) are not held by the budget, so a transition never
    sticks at coarse.
- **Its own phase in the frame log.** Bake work is counted next to raster, as
  `gradient_bakes` (count) and `gradient_bake_ms`, in the frame stats and the frame
  log (A4's frame-log work, #1868). A bake spike then shows as itself, not as raster
  time.

### Considered and not chosen: a gradient shader

The alternative is a fragment shader that evaluates `t` per pixel, with stops in a
uniform or ramp texture.

- **Linear gradients.** `t` is affine, so this would be cheap.
- **Radial and conic gradients.** These need `length`/`atan2` per fragment, and GPU
  math differs from Rust `f32` libm in the last bits. That is failure mode 4 again.
- **Ordering.** It also needs either a new `DrawKind` outside the
  colours→images→glyphs order (the z-order trap) or a new vertex format in the image
  pipeline.
- **Verdict.** Baking reuses the CPU math and the image ordering as they are.
  Revisit a shader only if the bake shows up in counters, for example many large
  animated gradients.

## Plan, in order (each its own red-first PR off develop)

**A2a: delete the dead GPU gradient path.** Pure deletion, and no pixel can change,
because the flag is hard-wired false.

- Remove:
  - `gpu_gradients_enabled`;
  - the three queues and their `Queued*` types;
  - `execute_with_gpu_gradients` and `flush_batches_for_gradient`;
  - `render_*_gradient_gpu*`;
  - `shaders/gradient.wgsl` and its pipeline;
  - the `gpu_gradients` case field in `scroll_cost_tests`.
- Gates:
  - the warning diff;
  - the renderer suite;
  - a board diff: identical.

**A2b: baked gradients.**

- **Red tests** (renderer lib, run by `cargo test -p rustkit-renderer --lib`):
  1. Each gradient kind draws as at most `pieces` quads, where `pieces` is 1 when
     unclipped. Develop draws thousands, so this fails first.
  2. Every gradient command yields at least one textured quad on every route: top
     level, opacity layer, backdrop-filter layer, clip mask, transform. This guards
     against failure modes 1 and 2.
  3. Z-order: a gradient under later text, colour and image, and over earlier
     content, matches the reference. This guards against failure mode 3.
  4. The bake does not depend on the scroll offset. The same gradient drawn at
     several scroll offsets bakes once (one cache entry) and matches the reference
     at each offset. Long thin diagonal and rounded gradients past 8192 texels a
     side are tiled and cover the whole rect.
  5. Churn, animated: a transitioning gradient draws at fine detail on every frame,
     and a static gradient's LRU entry survives 100 frames of it.
  6. Churn, live resize: the size changes for 10 frames and then holds, with at
     most 1 LRU insert.
  7. Budget: several large uncached gradients in one frame stay within the bake
     budget, and `gradient_bake_ms` is reported.
- **Parity oracle.** The old quad emitter is kept under `cfg(test)` as the
  reference until A2b lands. Each case is drawn both ways and compared.
- **Matrix:** linear at 0, 90, 135 and 180 degrees; radial circle and ellipse at the
  four size keywords; conic; repeating with px and with %; opaque and translucent
  stops; rounded radius; rect clip, rounded clip and rotation; area below and above
  100k px.

### Parity: tolerance and evidence

| case | bar against the CPU path |
|---|---|
| opaque stops, 1:1, no transform, **rect at whole-pixel positions** | byte-identical |
| any rect at a fractional position | at most 1 LSB per channel, and judged against Chrome where cell edges move |
| translucent stops or rounded-edge coverage | at most 1 LSB per channel. The texture holds 8-bit straight alpha, the CPU quad holds an f32 colour, and both round at the blend. |
| axis-aligned and translucent | may differ by more. The CPU strips are `width + 0.5` and overlap by half a pixel, so translucent strips double-blend there. The baked texture does not. Judged against Chrome: must not move away. |
| under a scale or rotation | judged against Chrome, not the CPU path |

**Byte-identical parity holds only for rects at whole-pixel positions; everywhere
else the bar is 1 LSB.** With nearest sampling, a textured quad at a fractional
origin puts its cell edges where the rasterizer's sample points fall, and that need
not match the coverage of the CPU's separate quads. The parity matrix pins its
byte-identical cases to integer origins.

If 1 LSB is not acceptable, bake to `Rgba16Float` instead (twice the memory) and
expect byte-identical results at whole-pixel positions, everywhere except the strip
overlap.

**Page evidence:**

- **`websuite/gradient-backgrounds`.** 18 linear and 6 radial, 800x600. Develop vs
  A2b must be identical outside the cases in the table. The diff against Chrome must
  be no worse than develop's (18.88% at the time of 4c1fc4476; re-measure the
  develop number on the day).
- **Board80 replay capture diff, as in #1869, compared with
  `realsite_har.py compare` (#1871).** A capture whose `settle_stats` has
  `cut_short` or `fell_back` is a settle fallback, not a full frame, and is not
  compared (#1869's digitalocean "diff" was one). Sites are identical, or each
  differing site is checked against Chrome and must move toward it. Noisy sites are
  recaptured.
- **Culling.** The kitchen-sink culled-versus-unculled comparison stays byte-exact.

## Expected cut

Counters gate the change. Wall-clock time is reported only.

| page | quads per step after A1 | after A2b (expected) | bytes uploaded per step |
|---|---|---|---|
| yahoo | 66.8k | **~35k** (the one on-screen gradient: 32k quads → 1) | 8.0 MB → ~4 MB |
| autotrader | 19.6k | ~10.5k (radial 9.1k → a few) | 2.4 MB → ~1.3 MB |
| built-in feed | 434k | ~1k | 52 MB → < 1 MB |

- **Yahoo time.** The frame-log raster was 14.9 ms for ~69k quads, and the cost
  scales roughly with quads. A1 plus A2b should bring yahoo's raster to about **7-8
  ms**. That is an estimate to check in the frame log, not a gate.
- **Bake cost.**
  - A static gradient bakes once per key and is then a cache hit while scrolling:
    about one frame of today's cell loop, paid once instead of every frame.
  - An animated gradient pays a bake and a pooled texture upload (up to ~400 KB)
    every frame, with no LRU churn. That is roughly today's per-frame cell loop plus
    the upload, so it is not cheaper than today, and this plan does not claim it
    is.
- **Gates:**
  - quads and `bytes_uploaded` per step on the probe pages (above);
  - `batch_flushes` not up by more than the number of gradients interleaved with
    overlapping colours;
  - the pixel bars above.

## Out of scope

- **`GradientText`** (background-clip: text). This is a separate command that is
  drawn through glyph shapes. It may reuse the bake later.
- **`GradientPolygon`** (SVG).
- **Chrome's gradient dithering** (`dither.rs` exists but the CPU gradient path does
  not use it). Adding it changes pixels on purpose. That is a separate row, measured
  against Chrome.
- **Device-pixel-ratio baking.** The CPU path works in CSS px. Baking at device px
  would look better on 2x displays, but it changes pixels, so it is a later row.
