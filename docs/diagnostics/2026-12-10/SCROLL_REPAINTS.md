# SCROLL-LAG-2 (a): what a pure scroll frame costs, and why

Row SCROLL-LAG-2 (a) on PLAN-z. Investigation only: no fix in this PR. The fix route is the lead's
call from the plan at the end.

Inputs:
- The owner's frame log from a release build on aftermath (fe00a6f50, #1857 frame log),
  `frames-20261210T224955-32281.jsonl`, summarised with `tools/frames/summarize.py` and the
  per-site breakdowns below.
- New counters from `scroll_repaint_probe` (this PR), run on an aftermath lane at develop
  bca52dacc plus the probe (29fb5f034).

Chrome was not measured here. The Chrome side is phase 2 (real-window, paired against
Chrome 148.0.7778.216). Every number in this note is ours.

## 1. What a pure scroll does today (content thread, the default)

1. **Window thread.** A trackpad or wheel event becomes `PageCmd::Input(PageInput::ScrollAt)`
   on the content thread (`webview_rustkit.rs` `scroll_at`).
   - `coalesce()` (`page_protocol.rs`) merges moves, renders, resizes and live turns, but
     **not scrolls**. Every trackpad event (about 120 a second) is its own command.
2. **Content thread.** `wheel_phase_at` → `scroll_by_wheel` → `Engine::scroll_view`, which runs
   the following steps for every event:
   - It sets the offset and calls `render(id)`. With no presenter on this thread, that builds a
     `FrameCommit`:
     - The list is shared through an `Arc`, except that `with_root_scrollbar` deep-copies the
       whole list whenever the root has a styled scrollbar.
     - The commit is sent as `EngineEvent::FrameCommitted` and kept in `page_commits`.
   - `bindings.set_scroll_state` + `notify_scrolled`: the page's scroll listeners run.
   - `flush_script_dom_writes(Scroll)`. Then, depending on what the page did:
     - nothing (only a scroll), or
     - a list rebuilt over the same boxes, when an element scrolled or a canvas drew
       (`relist_after_element_scroll`), or
     - a paint-only animation frame (`paint_animation_frame`), or
     - a relayout.
   - Then `publish_commit`.
3. **Window thread.** `Presenter::present` takes the newest commit for the view:
   - **acquire**: `get_current_texture`, logged as "composite";
   - **execute**: `Renderer::execute` walks **the whole display list** at the new offset, logged
     as "raster". It culls the commands whose bounds it knows, turns the rest into quads,
     uploads them and submits;
   - **present**.

**Nothing is retained between frames except the display list itself.** There are:
- no raster tiles;
- no layer textures kept across frames (the opacity and clip layers of LAT13 live only inside
  one frame);
- no presenter-side scroll (M4b in `docs/design/THREADS_PLAN_2026-10.md` is planned, not built).

A scroll that changes nothing else re-rasterises everything the cull lets through, every frame.

## 2. The owner's log, pure scroll frames only

These are scroll frames with no full rebuild and no layout pass. Medians; "page" and "present"
are the two threads' work.

| site | frames | interval p50/p90 | input→present p50/p90 | page thread | present thread | over 16.7 ms by `frame_ms` |
|---|---|---|---|---|---|---|
| wikipedia | 678 | 16.7 / 16.8 ms | 48 / 49 ms | 5.1 ms (paint 4.6) | 16.1 ms, of which **composite 15.0** | 642 |
| yahoo | 182 | 16.1 / 16.9 ms | 137 / 217 ms | 10.4 ms (dispatch 10.3) | 15.9 ms (raster 14.9, 69k quads) | 169 |
| autotrader | 152 | 36.3 / 45.9 ms | **3.6 / 5.2 s** | 31.1 ms (dispatch 30.6) | 35.6 ms (raster 35.6, 114k quads) | 152 |

- **Wikipedia already scrolls at 60 fps.** Its "composite" is the wait in `get_current_texture`
  for the next vsync: 656 of its frames show composite over 10 ms and an interval under 20 ms.
  - `frame_ms` sums that wait into the frame's work, so "645/677 over budget" is an accounting
    artifact of the log. The real work is about 6 ms.
  - Fix in the frame log: split the acquire wait out, as `input_wait_ms` already is.
- **Yahoo** runs at about 60 fps only because page and present overlap on two threads. Raster
  alone is 14.9 ms, at the edge of the budget.
- **Autotrader** is raster-bound at about 28 fps (36 ms a frame on the window thread).
  - Its input-to-present of 3.6 s is a backlog: each trackpad event costs about 31 ms on the
    content thread and nothing merges them (see 1).

## 3. Counters at the base: `scroll_repaint_probe`

The probe uses a 1280x800 headless view and 30 steps of 100 px (fewer when the page ends sooner).
Each step:
1. `scroll_view`;
2. one 16 ms live turn;
3. the view's list drawn at the new offset with the renderer in measure mode.

The numbers are medians per step. Replayed pages come from aftermath's HARs (`tools/replay/server.py`,
`--time-scale 0`, loopback); misses were 1 for wikipedia, 24 for yahoo and 7 for autotrader.

| page | list rebuilt | by | items / commands | culled | quads | quads off screen | bytes uploaded |
|---|---|---|---|---|---|---|---|
| article (built in) | 0/30 | - | 3,632 | 3,570 | 3,791 | 209 (6%) | 0.58 MB |
| feed (built in) | 0/30 | - | 5,209 | 3,488 | **13.8 M** | 13.4 M (97%) | **1.66 GB** |
| wikipedia article (replay) | 30/30 | animation frame (28), relayout (3) | 10,168 | 1,370 | 16,244 | 8,519 (52%) | 2.0 MB |
| yahoo (replay) | 13/13 | relayout (15; restyle 1,700, 2 layout passes a step) | 4,272 | 111 | 69,164 | 28,018 (41%) | 8.3 MB |
| autotrader (replay) | 30/30 | animation frame (29) | 9,251 | 877 | 102,459 | **88,802 (87%)** | 12.3 MB |

Notes on the table:
- "Bytes uploaded" counts vertex and index bytes only (the draw arena). Glyph-atlas, image and
  clip-mask texture writes are not counted.
- The draw's CPU time is printed by the probe for reference only. It is not a gate number.

Quads by command kind, per step (the largest only):

| page | kind | drawn | culled | quads |
|---|---|---|---|---|
| feed | LinearGradient (`135deg`, 280x120) | 400 | 0 | 13,428,800 (33,572 each: one quad per pixel) |
| feed | BoxShadow | 401 | 0 | 347,152 |
| wikipedia | FillPolygon | 8,220 | 0 | 8,222 |
| yahoo | LinearGradient | 12 | 0 | **46,624** (67% of the frame) |
| yahoo | RoundedRect | 25 | 23 | 14,326 |
| yahoo | FillPolygon | 3,762 | 0 | 3,812 |
| autotrader | RadialGradient | 1 | 0 | **54,646** |
| autotrader | BoxShadow | 185 | 0 | **35,780** |
| autotrader | FillPolygon | 7,258 | 0 | 3,272 |

### Four findings, in order of size

1. **Gradients are rasterised as quads on the CPU, one per pixel, and never culled.**
   - `gpu_gradients_enabled` is hard-wired `false`. 4c1fc4476 disarmed `RUSTKIT_GPU_GRADIENTS`
     because its queues are never drained, so `render_linear_gradient_gpu` is dead code.
   - `draw_linear_gradient` draws strips for an axis-aligned gradient with no radius, clipped to
     the viewport (`visible_strip_range`).
   - Any diagonal gradient, any gradient with a border radius, and every radial or conic one is
     drawn **cell by cell**: 1x1 px cells up to 100,000 cells, coarser above that.
   - `cull::paint_bounds` has no arm for gradients, so off-screen gradients cost the same as
     visible ones.
   - Effect: 67% of yahoo's quads, 53% of autotrader's, and nearly all of the feed page's.
2. **Box shadows and vector shapes are never culled.**
   - `paint_bounds` returns `None` for `BoxShadow`, `FillPolygon`, `GradientPolygon`,
     `Polyline`, `Line` and the circles, ellipses and form controls.
   - All of them have finite bounds:
     - a shadow is its rect, moved by its offset and grown by spread plus the blur's reach;
     - a polygon is the box around its points plus the stroke.
   - Autotrader's 185 shadows are 36k quads, the off-screen ones included (87% of that page's quads are off screen).
3. **Lists are rebuilt on scroll by animations, not by the scroll.**
   - On wikipedia and autotrader, a running animation repaints the whole list through
     `paint_animation_frame` on every turn, about 10k items each time. That is wikipedia's
     4.6 ms of paint.
   - With a retained raster, every one of those rebuilds would also throw the raster away.
   - Yahoo's replay restyles and relays out on every step; that is cause (b), SCROLL-FULL-REBUILDS.
4. **Scroll input is not merged.** One `ScrollAt` runs per trackpad event. That is the
   autotrader backlog (cause c territory, but it decides whether (a)'s gains reach the screen).

## 4. Plan (smallest first; each is its own PR, red first, counters as the gate)

The gate for each step is the probe's counters (quads, off-screen quads, bytes uploaded) on the
same five pages. Wall-clock time goes in the phase-2 real-window run against Chrome, report-only.

| # | Change | Expected counter effect (from the table) | Size and risk |
|---|---|---|---|
| A1 | **Cull what has bounds**: `paint_bounds` arms for the three gradients (their rect), `BoxShadow` (shadow rect + blur reach + offset; inset = the box), `FillPolygon`, `GradientPolygon`, `Polyline`, `Line`, and the circles and ellipses (points + stroke). The order-flush rule in `cull.rs` already covers culled commands. | autotrader quads 102k → ~14k (off screen 89k → ~0); feed 13.8 M → ~0.5 M; wikipedia off screen 8.5k → small | S. Risk: a bound that misses a pixel; `culled_frames_match_unculled_ones_at_every_scroll` extended to the new kinds guards it |
| A2 | **Gradient as one textured quad**: rasterise a gradient once into a small texture (cached by stops, geometry, size, radius) and draw it as an image quad; or finish the GPU gradient shader and drain its queue in order. The cache is the smaller step and reuses the image path's ordering. | yahoo 46.6k → ~12 quads (69k → ~23k a frame); autotrader −54.6k | M. Risk: banding and colour-space parity; pixel tests against the current CPU output and Chrome on `fixtures/` gradients |
| A3 | **Merge `ScrollAt` in `coalesce()`**: adjacent scroll steps of one gesture (same `gesture`, a `began` only on the first) become one, with the deltas summed, as Chromium merges wheel events once a frame. The input marks stay for the latency figure. | autotrader: ~31 ms of page work per *frame* instead of per *event*; ends the 3.6 s backlog | S. Overlaps cause (c); fine to land under (a) or (c) |
| A4 | **Frame log**: split the acquire's vsync wait out of `frame_ms` (`acquire_wait_ms`), as `input_wait_ms` is. | wikipedia's "642 over budget" becomes what it is: 60 fps | S, tooling (#1857 follow-up) |
| A5 | **Retained scroll raster (the Chrome model, smallest version)**: draw the scrolled part of the list once into a band texture (viewport width x viewport height plus a margin each way, within the device's texture limit), and on a scroll-only frame blit the band at the new offset and draw only the viewport-fixed and sticky runs over it. Redraw the band when the list's generation changes or the offset leaves the band. Fall back to today's full draw when a fixed or sticky run has scrolled content after it in paint order, when there is a `BackdropFilter`, or when the list changes every frame. | A scroll-only frame becomes one quad plus the fixed runs. It pays only where the list is stable between frames: today that is not wikipedia or autotrader (finding 3) until animations repaint only their own range | L. Ordering of fixed runs, memory per view (M5 will keep one per tab), invalidation |
| A6 | **Animation frames repaint their own range**: `paint_animation_frame` replaces the animated element's commands instead of rebuilding the whole list (and, with A5, damages only the band rect it covers). | wikipedia paint 4.6 ms → small; makes A5 pay on animated pages | M-L; shared with REBUILD-AUDIT |

Recommended order: **A1, then A2, then A3 and A4 in parallel**. Those take autotrader's raster
from about 102k quads to about 10-15k and yahoo's to about 20k, and remove the input backlog,
without a new architecture. Re-measure, then decide on A5 and A6 with the counters in hand: A5
is the Chrome model, but on the pages the owner hand-tested it would be invalidated every frame until
A6 lands.

Small things seen on the way (rows if wanted): `with_root_scrollbar` deep-copies the display list
on every scroll commit of a page that styles its root scrollbar; the probe's yahoo replay is a
shorter page than the live one (max scroll 1,076 px).

## 5. Reproduce

```bash
# aftermath lane (ulimit -n 10240); fixed pages only:
cargo test -p rustkit-engine --features headless --lib -- --ignored scroll_repaint_probe --nocapture
# plus replayed pages (HARs stay on their machine):
python3 tools/replay/server.py <site>.har --port 0 --time-scale 0 --no-tls &
SCROLL_PROBE_URL=<document url> SCROLL_PROBE_PROXY=http://127.0.0.1:<port> SCROLL_PROBE_OUT=<site>.jsonl \
  cargo test -p rustkit-engine --features headless --lib -- --ignored scroll_repaint_probe --nocapture
```

The probe runs in no suite (it is `#[ignore]`): it is a measurement, run by hand or by the
fix PRs as their counter gate.

Not verified:
- GPU time;
- texture upload bytes (glyph atlas, images, clip masks);
- whether the live yahoo page restyles on scroll the way its replay does;
- anything about Chrome.
