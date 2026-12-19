# Group A scroll and redraw checks

Measured on hiwave-macos develop `ee68e07da` (batch 217). The branch was
updated to `baf600602` (batch 218), which changed only CI scripts. The separate
[SCROLL-FASTPATH investigation](https://github.com/hiwavebrowser/hiwave/blob/ea4934c7/trench/z/SCROLL-FASTPATH-PLAN.md)
measured a median 10.1 ms between making a scroll frame and handing it to the
window on one live Yahoo replay. That measurement predates this patch.

## What changed

* The content thread forwards a new window scroll frame through its normal
  event channel before scroll handlers and passive wheel handlers run. A
  listener that can cancel the wheel still runs first. A listener that
  changes the page can send a second frame.
* A styled viewport scrollbar draws after the shared page commands in the
  same render pass. Moving its thumb no longer copies the page list.
* Paint-only animations outside the viewport keep updating layout boxes
  and hit geometry. The engine defers rebuilding the display list until a
  visible frame, scroll, capture or export needs it. Uncertain bounds take
  the usual paint path.
* A complete batch of HTML data attribute writes with no selector or CSS
  attribute dependency can avoid layout. Mixed writes, a partial mutation
  log, shadow roots, and pending work keep the normal path. Observers still run.

Deferred hover is excluded. The earlier Yahoo replays reduced restyles
without a consistent improvement in missed frames.

## Evidence

The content-thread regression test blocks a listener on a dialog. Before the
change the dialog arrived first. With the change the scroll frame arrives
first and a newer frame follows the listener's background change. This
checks delivery order without assuming a particular machine speed.

In the offscreen marquee fixture, ten ticks built ten lists on the baseline
and zero with the patch. Scrolling it into view matches a full relayout.
The styled scrollbar test checks both shared list identity and thumb pixels.
The unread attribute fixture saves one relayout and keeps the same frame.

After compilation finished, the article and card feed probes ran in order
baseline, candidate, candidate, baseline, with 30 steps per page per run.
Both builds reused the list on all 120 steps per build. All recorded work
counts matched, including uploads and submits. These pages still draw at
every new offset. Median headless draw times changed from 50.95 to 50.64 ms
on the article and 27.35 to 27.12 ms on the feed. Both changes are under 1%.

The selected engine tests passed (336 passed, 12 ignored). The renderer
suite gave the same result for the baseline and the patch on this Windows
host (202 passed, 3 ignored, 8 failures in gradient baking with identical
pixel difference counts). The engine tests needed a macOS-only guard on
the MSE audio test helper. The parity-capture and hiwave-mcp builds passed.

The frame API now carries a separate root scrollbar field. Display-list
JSON export needs mutable engine access to bring deferred paint up to date.

## Census2x quick comparison before Phase 1

Windows headless, parity profile, one paired round, three iterations per page.
Page set `5835edd58c1d`, tree `8190505c377a`. Both runs passed the load and
clock checks. Each completed 12/12 with zero engine errors. Six pages on
each build exceeded at least one phase budget. The geometric mean of the
six 2x warm time ratios increased by 0.02%, effectively flat in one round.
There is no matched Chrome 148 run here, so there is no Chrome-relative score.

| 2x page | Baseline warm ms | Group A warm ms | Group A mutation ms | Group A scroll ms |
| --- | ---: | ---: | ---: | ---: |
| elements-load | 6390.00 | 6377.25 | 4970.80 | 185.55 |
| elements-script | 7984.95 | 7936.30 | 5166.25 | 239.75 |
| svg-inline-load | 708.50 | 704.75 | 393.00 | 194.95 |
| svg-inline-script | 962.80 | 971.95 | 408.65 | 205.05 |
| svg-use-load | 234.70 | 236.35 | 134.75 | 55.40 |
| svg-use-script | 274.70 | 274.15 | 139.10 | 58.00 |

The mutation column sums toggle, append, text and remove. Each phase forces
layout and waits for a frame. Together they account for 65–78% of warm time
on the two large HTML pages. The baseline counter run returned no per-phase
engine counters, so these times alone cannot establish how many full rebuilds
occurred. The scroll phase calls `window.scrollTo` from ten animation frames.
It bypasses native wheel dispatch and cannot measure missed window vsyncs.

To repeat with the same generated suite and two parity-capture builds, set
`STRESS_SUITES` to the directory containing `census2x` and run

```powershell
python tools/stress/run.py --suite census2x --engine hiwave-headless --ab target/group-a-base.exe target/group-a-head.exe --rounds 1 --out target/group-a-runs --load-wait 120 --quick
```

## Phase 1 window-thread scrolling

The content-thread Mac adapter can now present a trackpad step using the
latest shared list before the page handles that step. Each step stays in
the page input queue with its original wheel delta and the position shown.
When adjacent steps merge, the page receives their summed delta and the
last absolute position. Clicks and hit tests remain ordering barriers.

* Ordinary scroller rectangles use document coordinates. Uncertain geometry
  and a document with any potentially blocking wheel listener send the
  start to the page. A live flag covers listeners added between paints.
  Once the page confirms that the window moved, the gesture can continue
  on the window. Mouse wheels, popups, app chrome, and styled root scrollbars
  stay on the page path. A step at the end of the window's range also goes
  back to the page for routing.
* Older commits can supply updated content without rewinding the visible
  offset. The page acknowledges the last adopted step. A script scroll or
  other independent page movement invalidates queued absolute positions.
  Navigation drops the old position. Both sides clamp to the latest range.
* Window-only frames use the `window-scroll` frame-log role. Count those
  presents when evaluating smoothness. Input marks go to one presenter.

### Phase 1 validation

On Windows, 350 selected engine tests passed and 12 were ignored. The five
new content-thread tests also passed in three serial runs with frame logging
enabled. One holds the page on a dialog, advances the window-side frame to
200 px, queues a link hit test, then advances to 275 px before releasing the
dialog. The hit resolves at 200 px. The final page offset, summed wheel delta
and last scroll listener reading all reach 275 px. This exercises the frame
state and the real content thread without a native window.

The parity-capture build passed. The modified adapter methods type-checked
in isolation against the Windows Rust libraries. A full Apple Silicon
cross-check stopped in the native dependencies because Apple SDK headers
were unavailable. The Mac build and missed-frame measurements remain open.

The Phase 1 headless quick run completed 12/12 cases with zero engine
errors in 147.6 s. Six cases still exceeded at least one budget. The
unmodified baseline rerun took 149.4 s, excluding an earlier control that
failed the load check. The two valid runs passed the clock checks. The
candidate's geometric mean warm time across the six 2x pages was 0.8%
lower. Individual results varied considerably, and the harness flagged
noisy cases. This is a functional check with no demonstrated speedup.

## Next measurements

1. On the Mac, set `HIWAVE_CONTENT_THREAD=1` and `HIWAVE_FRAME_LOG=1`.
   Alternate `HIWAVE_WINDOW_SCROLL=0` and `HIWAVE_WINDOW_SCROLL=1` on the
   same binary to isolate Phase 1. Run at least three pairs of Yahoo replays
   with the same recording, viewport, input cadence and Chrome reference.
   Record missed vsyncs per 100, p50, p90 and worst input-to-present time.
   Split queue wait, frame handoff and presentation. Check wheel cancellation,
   sticky and fixed content, inner scrollers and scroll-linked effects.
2. Check how many gestures stay page-routed. If global blocking flags or
   uncertain scroller geometry dominate, narrow those regions and verify
   cancellation and scroll chaining again before enabling more cases.
3. For Census2x, trace the four mutation phases through forced layout and the
   next frame. Count full style walks, layouts and list builds per change.
   First eliminate duplicate work for an unchanged document after a forced
   read. Then compare incremental updates against a full layout and paint.
