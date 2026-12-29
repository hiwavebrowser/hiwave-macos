# Group C · Where a scroll or HTML edit redraws the page

The control is `3441d537e`. The candidate changes the synchronous layout
read, paint command generation and duplicate frame presentation. A
relayout request can now complete without walking all the boxes, building
a new display list or drawing another copy of the same frame. These are
separate decisions. The [frame log](../FRAME_LOG.md) distinguishes them.

## Aleph trace

Aleph indexed 996 files in the main pass (30,237 symbols, 27,836 call
edges). The JavaScript parser was missing in that pass. A separate
index of those 58 files found 1,961 symbols and 1,168 call edges.
I repeated the query on an extract of the final Rust functions from
13 files (93 symbols, 85 edges) and checked the call sites in the
source. The separate indexes
do not resolve edges between them. The graph shows possible calls.
It gives neither the number of calls per frame nor their cost. In
particular the bindings callback and cross-thread handoff need a
source check.

To repeat the caller search from the checkout with Aleph installed,
run the following. The build writes an index in `crates/.aleph`.

```powershell
aleph build crates --full --json
aleph query CALLERS display_list_for -d crates
aleph query CALLERS relist_after_element_scroll -d crates
aleph query CALLERS render_step -d crates
aleph query CALLERS repaint_over_layout -d crates
```

### What happens after a wheel input

1. In [the engine](../../../crates/rustkit-engine/src/lib.rs),
   `scroll_view_with_commit` can publish the offset through `render_step`
   using the existing list. Then it calls `notify_scrolled`. This ordering
   lets the window show the movement before a listener finishes.
2. A write followed by a geometry read can invoke the callback installed
   by `forced_layout_for`. It runs `lay_out_document` →
   `lay_out_document_pass`. After a successful `spliced_build`, the
   [forced layout code](../../../crates/rustkit-engine/src/forced_reuse.rs)
   can use [prepare_resize](../../../crates/rustkit-layout/src/incremental.rs).
   Previously even a one-block splice ran full layout.
3. After the listener, `flush_script_dom_writes` →
   `flush_script_dom_writes_and_follow` → `flush_script_dom_writes_once`
   can call `relayout` → `relayout_uncounted`. Prefer the measured tree
   if its inputs still match. A speculative paint build used to replace
   the full document's element count with a partial count, which could
   prevent the next size edit from reusing that tree.
4. A restyle or layout publication can call `render` → `render_step`
   again at the same offset. The content thread can share the previous
   command buffer after comparing commands. It keeps the new input,
   geometry and wheel information. This comparison skips ordinary
   offset changes.
5. [RustKitView](../../../crates/hiwave-app/src/webview_rustkit.rs)
   collects commits and calls `present_latest`. In
   [the presenter](../../../crates/rustkit-engine/src/presenter.rs),
   `WindowSurface::present_commit` checks `present_choice` and
   `same_window_frame` before `Presenter::present` → `present_frame`.
   The new check requires the actual successful draw to match, including
   navigation, offset, extent, viewport, fonts, overlays and canvas color.
   Live GPU content, arriving images, a stale draw, resize, clear or
   render failure prevent this shortcut.

### Eight production callers of Engine::display_list_for

| Caller | Why it runs | What can avoid a full list |
| --- | --- | --- |
| `relayout_uncounted` | Layout publication, including measured script writes | A local resize that produced no paint before or after can keep the list. Geometry and hit testing still update. |
| `repaint_script_restyled` | Script paint edits | [Patch the existing background commands](../../../crates/rustkit-engine/src/background_patch.rs) when all changed boxes qualify. |
| `repaint_declared_paint` | Whole-page class paint | Still builds a list. A root class can affect many descendants. |
| `repaint_restyled` | Interactive restyle such as hover | Still builds a list. |
| `relist_after_element_scroll` | Nested scrolling, selection and canvas updates | Still stamps element offsets and builds a list. |
| `repaint_over_layout` | A child frame changed in `pump_frames` | The parent can reuse layout but still rebuilds its commands. |
| `paint_animation_frame` | Animation paint | Still builds a list when new commands are needed. |
| `catch_up_animation_list` | Deferred animation paint | Rebuilds a list that fell behind. |

To map a slow hold to this table, read `list_builds` on the existing
`rustkit_engine::wgate` warning. In table order the labels are `layout`,
`script`, `root_class`, `interaction`, then one of `element_scroll`,
`scrollbar`, `canvas`, `scroll_canvas` or `selection`, followed by
`child_frame`, `animation` and `catch_up`. A simultaneous element scroll
and canvas write counts as one `scroll_canvas` build. The label describes
the caller. For instance, `layout` includes publishing a previously
measured tree. Read the stage times to see whether layout itself ran.

The ninth caller Aleph returns is a canvas test. The production calls
all lead to `DisplayList::build_replacing` → `render_stacking_context`.
Skipping a duplicate present there would be too late to save the walk.

## What qualifies

* The resize path follows a single numbered width or height edit with
  matching document, style, font and environment inputs. The existing
  large-page heuristic needs two setup reads in this workload. The
  replacement uses normal block layout and checks margins, available
  space, overflow and surrounding flow. A change that can move a
  sibling falls back. A height change must end at a fixed-height parent
  with no following sibling. Unpainted leaf reuse also requires the
  exact published tree. Another synchronous read in the same turn may
  be based on an unpublished tree.
* A solid or rounded background must already have a unique command.
  Entering or leaving transparent paint changes the command count and
  requires regeneration. The first color can skip layout even when it
  needs a new command. Changed descendants, selection, animations,
  resource-bearing lists and ambiguous fragments cannot use this
  patch. The index holds at most 4,096 positions. After a second
  consecutive patch the engine can recycle a previous buffer once the
  renderer releases it. A one-off patch keeps no spare buffer.

## Measurements

Windows headless, parity profile, same machine and static 31,614-element
Census2x HTML. The [scroll listener probe](../../../crates/parity-capture/examples/scroll_mutations.rs)
runs a fresh view for each handler. Each arm ran twice in control,
candidate, candidate, control order. Values are pooled medians of
whole-millisecond samples. The first background change creates a
command. Width reads use the first two steps to establish reuse.

| Scroll step | Samples per arm | Control ms | Candidate ms |
| --- | ---: | ---: | ---: |
| Background, first | 2 | 315 | 36.5 |
| Background, steps 2–8 | 14 | 34 | 14.5 |
| Width and offsetWidth, first | 2 | 298.5 | 299.5 |
| Width and offsetWidth, second | 2 | 311.5 | 303.5 |
| Width and offsetWidth, steps 3–8 | 12 | 120 | 23 |
| Unread metadata, steps 2–8 | 14 | 2 | 2 |
| Intersection observer, steps 2–8 | 14 | 2 | 2 |

Across all 16 timed steps per arm, total background work fell from
1,123 to 280 ms. Width edits fell from 2,671 to 1,483 ms including
setup. A separate 16-step candidate run patched 15 backgrounds and
skipped layout on all 16 color edits. It performed 14 local resizes
and reused the list on all 14. The first two measurements still cost
289 and 308 ms. Even the repeated width case exceeds 16.7 ms.

### Tracing a remaining scroll stall

[The nested scroll probe](nested_scroll.py) adds a 160 × 90 px panel
with a single gradient child. The rest of the document sits outside it.
It alternates between 0 and 80 px and checks both offsets after every
script action. All 16 checks passed in each run. Each median covers eight
script actions for the indicated scroll target.

| Page and build | Window ms | Panel ms |
| --- | ---: | ---: |
| Static HTML, control | 2 | 21.5 |
| Static HTML, candidate | 2 | 21 |
| Candidate plus 40,000 unrelated text lines | 3.5 | 46 |
| Candidate plus 80,000 unrelated text lines | 7 | 83 |

All eight panel movements on the largest page logged
`list_builds=element_scroll:1`, 0.0 ms layout, 66.6–71.3 ms building
the display list and 11.0–15.7 ms rendering. The 160 px panel did
the same work in every case. Its cost grew with content outside it.
This reproduces a stall of a similar duration to the field report.
The source of the eBay stall is still unknown.

### Census2x quick comparison

Two interleaved rounds of the two HTML pages used page set
`5835edd58c1d` (tree `8190505c377a`). All four runs passed the host load
and clock checks. There were no engine errors or broken pages. The
table shows medians of the two runs, in milliseconds.

| Phase | Static control | Static candidate | Script control | Script candidate |
| --- | ---: | ---: | ---: | ---: |
| Page total | 1059.0 | 1058.6 | 2174.2 | 2194.5 |
| Class toggle | 176.4 | 173.2 | 184.3 | 185.8 |
| Append | 175.6 | 175.3 | 184.4 | 187.4 |
| Text | 143.5 | 141.2 | 147.6 | 152.9 |
| Remove | 148.0 | 144.5 | 153.3 | 155.4 |
| Scroll | 20.7 | 21.3 | 21.8 | 21.4 |

The static total was flat. The scripted total rose 0.9%, with the
direction reversing between rounds. Static time to load rose from
328.4 to 333.9 ms. There is no consistent overall speedup in these
two rounds. All four mutation phases exceeded budget on both pages
in every run. These pages do not repeat the localized listener edits.

### What still costs a full pass

In the scripted replay the first root class toggle showed
`layout_skipped=true` and `list_builds=layout:1` together. That entry
spent 93.1 ms building boxes, 0 ms in layout and 20.0 ms making a list.
The next three HTML mutations each reported `forced_reuse=hit` and
`list_builds=layout:1`. Their initial synchronous layout still took
42–47 ms each and their display lists took 21–25 ms. These timings
are from one diagnostic replay, separate from the paired runs. They
show why a count of relayouts or even reused trees alone can mislead.

## Next targets

1. Keep nested scroll content and the scrollbar thumb in separate
   command ranges. `DisplayList::open_scroll_of` currently adds a transform
   only at a nonzero offset. A jump to or from zero changes the shape of
   the list. A retained range needs a stable transform and must account
   for offscreen culling, clips, fixed descendants, sticky shifts, and
   hit testing. Start with a single non-nested scroller whose children
   are fully recorded. Compare pixels and hit targets at both ends and
   across the zero crossing. Use the unrelated-line probe to check
   that the cost stops scaling with the rest of the page.
2. Remove the first two expensive measurements by recording the
   minimum provenance needed at publication. Check one-off page load
   and memory before retaining a second tree. Keep full layout where
   the edit moves surrounding flow.
3. For root classes, identify affected descendants from matching rules
   before rebuilding boxes. A rule that repaints the whole page still
   needs its drawing commands updated. The current localized color
   patch excludes lists containing image resources, which limits its
   coverage on shopping pages.
4. For `child_frame` builds, retain the frame's clipped command range
   in the parent. Only replace that range if the iframe bounds and
   ordering agree. Profile this when a real trace shows these builds.

## Verification and reproduction

Across bindings, engine, layout and renderer, 426 focused tests passed
and five were ignored. The scripted replay compared 31,614 elements,
13 action results, five HTML frames, 22,475 display commands (22,852
after expanding batches) and two SVG captures. The results matched.
These are Windows headless tests. They do not measure native macOS
window presentation, Chrome frame loss, or live eBay performance.

Follow the [fixture and build instructions](../2026-12-13/GROUP_C_HTML.md#reproducing-the-measurements)
for each revision. Use the control revision's own listener example
for its eight-step run. Save the capture binaries as
`target/c9-control-capture.exe` and `target/c9-holds-capture.exe`.
Set `STRESS_SUITES` to the pinned suite directory.

```powershell
target/group-a/parity/examples/scroll_mutations.exe target/c3-input.html 16
python docs/diagnostics/2026-12-14/nested_scroll.py target/c3-input.html target/c9-control-capture.exe target/c9-holds-capture.exe
python docs/diagnostics/2026-12-14/nested_scroll.py target/c3-input.html target/c9-holds-capture.exe --extra-lines 40000
python docs/diagnostics/2026-12-14/nested_scroll.py target/c3-input.html target/c9-holds-capture.exe --extra-lines 80000
python docs/diagnostics/2026-12-13/scroll_replay.py target/c3-pages target/c9-control-capture.exe target/c9-holds-capture.exe
python tools/stress/run.py --suite census2x --engine hiwave-headless --ab target/c9-control-capture.exe target/c9-holds-capture.exe --rounds 2 --out target/c9-timing-run --load-wait 120 --quick --only elements-load-2x --only elements-script-2x
```
