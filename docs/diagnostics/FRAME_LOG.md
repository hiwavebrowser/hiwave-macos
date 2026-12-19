# Frame log (SCROLL-LAG phase 1)

A per-frame timing log for hand tests: which frames are slow while you scroll, which phase
took the time, on which thread, and whether the page was rebuilt.

## Run it

Use the usual hand-test command with `HIWAVE_FRAME_LOG=1` in front:

```bash
HIWAVE_FRAME_LOG=1 cargo run -p hiwave-app --features rustkit --release 2>&1 | tee ~/Library/Logs/hiwave/live-$(date +%Y%m%dT%H%M).log
```

Browse and scroll as usual, then quit the app. The frame log is written next to the live log:

```
~/Library/Logs/hiwave/frames-<YYYYMMDDTHHMMSS>-<pid>.jsonl
```

The name has the local time the first frame was drawn and the app's process id. No file is
made until a frame is logged. The live log also has a line
`Frame log: writing one line per presented frame path=...` with the file's path.
`HIWAVE_FRAME_LOG_DIR=<dir>` writes the file somewhere else.

## Diagnosing a long scroll

The desktop content thread normally prints one routine relayout per view
per second. `omitted` counts intervening messages. Load and resize events
still print individually. Set `HIWAVE_RELAYOUT_LOG=1` for the full stream.
Frame logging also enables the full stream. Headless captures keep their
existing detail.

A `rustkit_engine::wgate` warning marks a hold of at least 50 ms.
Check whether it names the content thread or the window. A content
hold can delay the next page update while the window continues to
scroll a previous frame. A hold that completed any relayouts includes
their count and the slowest one's cause, duration, dirty node count,
full invalidation reason, layout skip and forced layout reuse result.
These details overlap the stage timings. Do not add them to the total.

Look for `list_builds` on that same warning. For example,
`list_builds=script:1,element_scroll:2` means one script restyle and
two nested scroll operations each rebuilt a whole display list during
the hold. The counts include nested calls across the entire hold.
Only the slowest relayout contributes `slowest_cause`. The field is
absent when no full list was built. Patching a color can still add to
`display_list_ms`. No extra messages are emitted.

In the frame summary, compare input wait, layout passes, raster time
and the drawable wait. Frequent index builds during a scroll suggest
display lists are being replaced. The number skipped by the index is a
subset of all culled commands. Glyph atlas retries can add another walk
of the list. A per-pass fallback means the glyphs did not fit in the atlas.

## Distinguishing a layout request from a full redraw

One `relayout` message can describe a small edit. Look for
`local_resize=true` when a synchronous geometry read measured a single
block and `paint_patch=background` when a restyle updated existing drawing
commands. A later write in the same task can still require more work.
The debug-level `Block resize needs full layout` message gives the reason
a candidate failed the geometry checks.

The headless `scroll_mutations` example prints changes in three cumulative
`RelayoutStats` counters. `block_resizes` counts local measurements,
`lists_reused` counts geometry updates that kept the same display list
for a block with no paint, and `background_patches` counts successful
recolors. These overlap. None of them counts frames presented by the OS.
See the [Aleph redraw trace](2026-12-14/GROUP_C_REDRAWS.md) for the
callers and the reproduction steps.

For an inner scroller, compare `RelayoutStats.panel_edits` (one range
replaced) with `relists` (a new list over the same boxes). The latter
also includes selection, scrollbar hover and canvas refreshes. The
[panel replay](2026-12-14/GROUP_C_PANELS.md) checks both motion and pixels.

## Read it

```bash
python3 tools/frames/summarize.py ~/Library/Logs/hiwave/frames-<stamp>-<pid>.jsonl
```

It prints:

- frame time p50, p95 and p99 (the frame's work; waiting is reported apart, as `input_wait_ms` and `acquire_wait_ms`);
- the number of long frames (over 16.7 ms and over 50 ms), overall and during a scroll;
- the interval between scroll frames (a gesture's first frame is left out: its interval is the idle
  gap before the gesture), the time from input to present, and the input's wait for its frame;
- the frames grouped by the phase that took most of their time;
- every full-page rebuild during a scroll;
- the worst 20 frames, with their phases, threads and work counters.

Add `--all` to include the browser's own views and redraws of a frame already on screen, or
`--worst N` to list more or fewer frames.

## What a line holds

There is one JSON object per presented frame, after a header line. The format is pinned by
`crates/rustkit-engine/src/frame_log_tests.rs`.

| field | meaning |
|---|---|
| `t_ms`, `interval_ms` | monotonic ms since the log started; time since this view's previous presented frame |
| `view`, `role`, `url`, `nav`, `generation` | the view (`page`, or `chrome` for the browser's own pages); the page address without its query; the commit drawn |
| `new` | `false` for a redraw of a frame already shown, such as a resize or the one-second refresh. A redraw has no page work. |
| `input` | the scroll input the frame answers: `kind` (`trackpad`, `wheel`, `scroll` for keys or the scrollbar), `dx`/`dy` summed over `events` steps, `phase` (`began`, `changed`, `none`); `null` for none |
| `input_to_present_ms` | from the oldest input's native event time to this present |
| `input_wait_ms` | how long the input waited for its frame: from its arrival to the frame's commit, less every phase and the input handlers' own time. Latency, not work: not in `frame_ms` |
| `acquire_wait_ms` | the presenter's surface acquire, `get_current_texture`, waiting for a drawable: vsync pacing or GPU backpressure. A page that keeps up at 60 fps waits most of each 16.7 ms here (pacing). On Metal it also blocks while earlier frames' GPU work holds every drawable, so a GPU-bound page reads as short frames and long acquire waits: `summarize.py` counts a wait over one vsync interval (16.7 ms) as GPU backpressure, on its own line, and flags those frames `GPU-BACKPRESSURE`. Waiting, not work: not in `frame_ms` or the long marks |
| `phases_ms` | `dispatch` (time inside input handlers no other phase claims), `script`, `style`, `layout`, `paint` (the page side); `raster` (the renderer's draw, with image uploads), `present`. Logs from before `acquire_wait_ms` had a `composite` phase (the acquire) inside `frame_ms`; `summarize.py` takes it out |
| `threads` | `page`: the thread that did the page phases (`main` unless `HIWAVE_CONTENT_THREAD=1`); `present`: the thread that drew |
| `counters` | `elements_restyled`, `boxes_laid_out`, `display_items` (what was painted), `layout_passes`, `style_builds`, `full_rebuilds` and `full_rebuild` (the whole box tree was rebuilt) |
| `raster` | command and draw counts, total culled, `indexed_skipped`, `index_rebuilt`, glyph atlas `rebuilds` and `per_pass` fallback |
| `frame_ms`, `over_16ms`, `over_50ms` | the frame's work (the phases summed) and the long-frame marks |

How the phases are counted:

- The page phases are what the page thread spent since its previous frame. Work that produced
  no new frame (a relayout that changed nothing) is counted in the next frame.
- A frame takes what its thread did since the thread's previous frame, whichever view the work
  was for. With the content thread off, the browser's own views (role `chrome`) share the thread,
  so work lands in the frame of whichever view commits next, usually the view it was for. Their
  frames are logged with `role: chrome`, and `summarize.py` leaves them out unless `--all`.
- A scroll is drawn first, before the page hears about it. The page's scroll listeners, and any
  relayout they cause, show up as the next frame. That frame has no input of its own;
  `summarize.py` counts it as part of the scroll if it comes within 300 ms.
- With the content thread off, the browser's own views present on the same thread as the page.
  Their phases are taken out of `input_wait_ms` like the page's own, though the input was still
  waiting then, so in that mode `input_wait_ms` reads slightly low.

## Cost

When the log is off, which is the default, each hook is a single cached flag test. No clock is
read, nothing is formatted, and no file is made.

When it is on:

- The work counters are counted, the same ones the perf gate uses with `RUSTKIT_WORK_COUNTERS`.
- Each frame formats one line, of a few hundred bytes, on the thread that drew it, and hands it to
  a writer thread over a bounded queue (4096 lines). The drawing thread never waits for the file.
  If the writer falls behind, lines are dropped and counted: a `{"dropped_lines": n}` line in the
  file.
- The writer opens the file with the first line and flushes it whenever it has written
  everything queued, so the file is up to date within moments of each frame. When the app quits
  (Cmd+Q, or closing its window), it also asks the writer to write out the rest and waits for
  it, at most 200 ms. If the app is killed instead, only lines still in flight are lost.
- The file stops at 512 MB.
