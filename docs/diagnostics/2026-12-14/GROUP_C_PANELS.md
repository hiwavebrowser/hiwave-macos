# Group C · Scrolling an element without repainting the document

## Finding

The [previous trace](GROUP_C_REDRAWS.md) showed 66.6–71.3 ms of list
building and zero layout time on every movement of a small panel on a
large page. The panel contained one gradient. The expensive work was
outside the panel.

A focused Aleph index of 110 symbols in 16 files again found five routes
to `Engine::relist_after_element_scroll`. Only `store_element_scroll`,
`refresh_layout_for_script_task` and `flush_script_dom_writes_once` can
request a pure element scroll. Scrollbar hover and selection need new
paint. The two script routes can also include a canvas update, which
must keep its own paint. The new route is `scroll_panel` on the page
thread and `Renderer::execute_retained` → `ScrollIndex::panel_parts`
on the drawing thread. Source inspection also found the wheel region
check in `window_scroll.rs` inside a macro that Aleph missed.

## What changed

The painter records the contents of each eligible overflow clip and the
end of its scrollbar commands. On a pure scroll, the engine clamps the
offset, updates the layout's hit-test position, then wraps the original
contents in the new translation and regenerates the scrollbar. Crossing
zero adds or removes the transform pair. The renderer uses the original
page index for the prefix and suffix. It draws the replacement without
applying the old visibility bounds. A command that used to be offscreen
can move into view.

A frame owns its replacement and a reference to one immutable base. A
later edit can reuse the base and path without retaining a chain of
frames. The window can still hold a previous frame. Captures and other
callers that require a contiguous command array can materialize it on
demand. The public `DisplayList.commands` field now uses `PaintCommands`.
It dereferences to a vector. Use `.into()` to assign a vector and
`.to_vec()` when an owned vector is required.

The optimization is conservative. It requires one saved element offset,
one matching clip, at most 128 recorded clips and a changed range of at
most 512 commands. Complex descendants, changed font inputs, image
resources, selection and animations can require a full list. The
existing `RelayoutStats.relists` counts full replacements and
`panel_edits` counts successful panel updates. Neither counts native
frame presentations.

## State-machine review

```mermaid
stateDiagram-v2
    Published --> Pending: DOM or wheel offset write
    Pending --> Pending: more writes
    Pending --> Published: replace one range or repaint
    Published --> Published: new layout or navigation
```

The window may acquire or release an immutable published frame at any
point. The model checks the page's published state after a flush. It
does not require the window to have drawn that state yet.

| Transition | Implementation | Abstraction in the TLC check |
| --- | --- | --- |
| Write | `rustkit-bindings/src/dom.rs:3565`, `rustkit-engine/src/lib.rs:6048` | Two element IDs with three possible offsets. Direct wheel updates and script writes use the same offset store. |
| Flush | `rustkit-engine/src/lib.rs:31309,31419`, `rustkit-layout/src/panel.rs:142` | One atomic publication on the page thread. With one saved offset and eligible paint, replace that range. Eligibility is an input to the model. Otherwise refresh the entire base. |
| Paint | `rustkit-engine/src/lib.rs:14051` | A new base includes all current offsets. Two alternating epochs represent other paint changes. |
| Navigate | `rustkit-bindings/src/dom.rs:126` | Reset offsets and replace the base. |
| Acquire and release | `rustkit-engine/src/presenter.rs:302,1241` | A window can hold one older immutable snapshot across edits and navigation. |

TLC 2.19 checked 24,480 distinct states. Whenever no writes were
pending, the published epoch and offsets had to equal the page state.
A reachability check witnessed a new patch while the window held a
different epoch. A negative control removed the single-offset guard.
Two writes moved both panels from zero to one. A single range then
published the first movement and lost the second. The shipping path
falls back in this case. This is a counterexample to the proposed
unguarded optimization. The previous full repaint handled both writes.

The model assumes immutable snapshots and successful painting. It
omits CSS, clipping, cross-thread delivery order, GPU failures, timers,
and any progress guarantee. It cannot prove pixel equivalence. In
particular a separate pixel replay caught a sticky descendant whose
layout position was static. Its sticky shift had changed but its old
commands were reused. Checking the computed position and sticky rule
now sends that case through full paint.

## Correctness checks

* `scrolling_one_panel_keeps_prior_frames_and_skips_full_list_builds`
  reproduced the full list build on the control. It checks both axes,
  return to zero, in-flight snapshots, a style edit and two scroll targets.
* `panel_scroll_rebuilds_sticky_descendants_even_when_laid_out_static`
  covers the pixel regression. A separate replay with plain, outlined,
  sticky and styled scrollbar cases compared nine frames and a final
  command list per case.
* `retained_panel_replaces_culled_content_and_preserves_both_neighbors`
  checks the visibility index across a replacement and both adjacent
  ranges. A separate varied-offset capture compared eight panel frames.

## Timings against the pushed build

Windows headless, parity profile. Run order was control, candidate,
candidate, control. Each run made eight window movements followed by
eight movements of a 160 × 90 px panel. The target offsets were 1, 50,
251, 410, 201, 5, 390 and 0 px. A separate read checked the window
and element offsets after every action. Captures were off for timing.

| Page | Panel median before | Panel median after | Total before | Total after | Lower bound on speedup |
| --- | ---: | ---: | ---: | ---: | ---: |
| Static Census2x fixture | 20 ms | <1 ms | ≥327 ms | <19 ms | 17× |
| Same plus 80,000 unrelated lines | 83 ms | <1 ms | ≥1,351 ms | <23 ms | 58× |

The capture tool truncates each action time to whole milliseconds.
The totals include the first scroll of each run, which built an index
and took 1–4 ms as reported. The candidate's 16 reported times summed
to 3 and 7 ms. Adding a full millisecond to **every** candidate sample
and using the control sums as reported gives the conservative ratios
above. A zero reading does not mean zero work.

The window-only medians were 2 → 2.5 ms and 6 → 6.5 ms. These samples
provide no evidence of improvement for ordinary window scrolling.
This measures script dispatch and headless engine work. It excludes
native input queuing, window presentation, GPU completion and display
refresh. It cannot establish an eBay, Chrome or whole-browser speedup.

Across the four crates 608 focused tests passed and seven were ignored.
The HTML replay matched all 13 actions, five frames and 22,852 unpacked
commands, and both SVG page captures matched.

### Broader Census2x check

Both builds completed both HTML pages twice with no engine errors.
The first control exceeded the host CPU-load threshold, so only the
second pair qualifies for a timing comparison. The static total changed
from 1,059.0 to 1,058.1 ms and the scripted total from 2,183.55 to
2,163.85 ms. All four mutation phases exceeded budget in every run.
One valid pair cannot establish a general speedup. The large gains
above apply to moving the inner panel on these fixtures.

The next coverage gap is resource-bearing pages. Supporting those
requires retaining the mapping through resource expansion and proving
that newly available images, canvas contents and child frames cannot
be obscured by a stale base.

## Reproduction

Use the parity profile and script-free fixture from the
[HTML probe instructions](../2026-12-13/GROUP_C_HTML.md#reproducing-the-measurements).
Save the parity-capture programs for `614d18762` and this change to
`target/c9-holds-capture.exe` and `target/c10-final.exe` respectively.
Run each timing comparison a second time with reversed binary order.
Run captures separately because each one requests a contiguous list.

```powershell
$probe = 'docs/diagnostics/2026-12-14/nested_scroll.py'
$base = 'target/c9-holds-capture.exe'
$candidate = 'target/c10-final.exe'
python $probe target/c3-input.html $base $candidate --vary
python $probe target/c3-input.html $base $candidate --vary --extra-lines 80000
python $probe target/c3-input.html $base $candidate --vary --capture
python docs/diagnostics/2026-12-13/scroll_replay.py target/c3-pages $base $candidate
```
