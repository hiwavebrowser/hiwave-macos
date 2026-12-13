# Group C · Scrolling long documents

The [previous Group C measurement](../2026-12-12/GROUP_C_ROOT_STYLES.md) showed that
scrolling loaded HTML was still over budget. The control here is
`9e9227770`. The two Census2x HTML workloads scroll a child window from
animation callbacks. A separate draw test exercises the window renderer.

## Why a scroll was expensive

The control did no layout on the steady scroll turns. On a scripted HTML
trace, it spent about 5 ms building a parent display list, another 4–5 ms
in rendering and about 11 ms outside the measured script, build and
render stages. The two render calls in a turn included an offscreen child
with no surface. The parent copied the child's entire list without its
scroll offset. Comparing this copy against the previous frame could skip
the draw while the child's reported scroll position changed.

A temporary slow-call trace identified four document walks for `base`
per steady scroll step. The live loop also looked for referrer metadata
and image elements repeatedly. Caching small resource queries cut time
outside the measured stages to about 0.5 ms in an intermediate trace.

## Changes

* Cache the document-order results of `meta`, `base` and `img` queries
  through the current DOM mutation generation. Each entry holds at most
  256 weak nodes and can represent an empty result. Shadow-including
  queries with shadow roots still walk their own tree.
* A script scroll can reuse the current image plan when the offset changed
  but the DOM and frame generations stayed the same. Explicit image writes
  and unplanned generations still trigger discovery.
* Keep a weak identity for the presenter's last list and the indices of its
  unique image and mask sources. Recheck missing images, videos and canvases
  at each draw.
* Build a vertical index of consecutive paint commands for lists of at least
  256 commands. Use the renderer’s existing conservative bounds. A run ends
  at a state change, an unknown bound, or after about 32 commands. Text
  travels with its decorations. Keep transformed, sticky and fixed runs.
  Window draws can omit offscreen images after resource discovery. A child
  frame keeps its image commands for the parent.
* Compose the child’s visible slices inside its clip with its own scroll,
  fixed and sticky translations. The parent can move independently. The
  child's full display list stays in document coordinates.

## What the first comparison missed

The first HTML-only comparison used an intermediate build and one control
sample failed the load check. The next comparison ran all twelve pages
with both arms passing that check. HTML scrolling sped up but inline SVG
scrolling regressed from 195.6 to 269.2 ms on the loaded 2x page and from
200.4 to 271.5 ms on the scripted 2x page. The old path was skipping
actual movement. Correctly painting the scrolled view made repeated
polygon copies and rendering costs visible.

The final change packs 8–128 consecutive same-color four-point polygons
from an SVG image into a shared array. Each still contributes the same
two triangles in order. The renderer transforms and clips a batch at
a time. The window hit region still uses the individual boxes. Display
list exports expose the new `fill_quads` operation. The replay expands
it for comparison against the old representation.

## Reproduction

Build each revision on Windows using the same parity profile. Save the
control and candidate as `target/c6-final.exe` and `target/c7-quads.exe`.
Set `STRESS_SUITES` to the root containing the pinned Census2x checkout.

```powershell
$env:CARGO_TARGET_DIR = 'target/group-a'
cargo build --locked --profile parity -p parity-capture
cargo test --locked --profile parity -p rustkit-renderer -p rustkit-svg -p rustkit-dom -p rustkit-engine --features rustkit-engine/headless --lib --no-fail-fast -- scroll svg_ polygon_transform painted_region frame_parent_repaint_tests render_no_clone_tests image_load_event_tests image_source_engine_tests lazy_image skip_identical_render_tests resource_tag_queries get_elements_by_tag_name --test-threads=3
node tests/stress/census2x/generate.js --out target/c3-pages
python docs/diagnostics/2026-12-13/scroll_replay.py target/c3-pages target/c6-final.exe target/c7-quads.exe
python tools/stress/run.py --suite census2x --engine hiwave-headless --ab target/c6-final.exe target/c7-quads.exe --rounds 2 --out target/c7-rerun --max-load 2.5 --load-wait 150 --quick
$env:P3_ROWS = '20000'
cargo test --locked --profile parity -p rustkit-engine --features headless --lib -- --ignored timing_of_render_and_scroll_on_a_large_page --nocapture
```

## Census2x quick comparison

The Windows headless runs were control, candidate, candidate, control.
The executable SHA-1 prefixes were `f31b5995` and `fe3e527f`. All four
runs passed the machine-load and clock checks, with all 12 pages
completing and zero engine errors. Each arm had some noisy pages,
including loaded 2x HTML in one candidate run. Treat these as local
timings. Quick mode did not produce an official Chrome-relative score.

The table uses each build's median across two runs. Scroll covers the
ten-step phase. Total includes all phases on that page.

| Page | Scroll before (ms) | Scroll after (ms) | Speedup | Total before (ms) | Total after (ms) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Loaded HTML 1x | 108.3 | 22.5 | 4.82× | 748.7 | 716.0 |
| Loaded HTML 2x | 201.6 | 24.2 | 8.34× | 1,547.9 | 1,390.4 |
| Scripted HTML 1x | 88.9 | 20.0 | 4.46× | 1,269.5 | 1,191.8 |
| Scripted HTML 2x | 230.8 | 25.2 | 9.16× | 2,963.3 | 2,653.7 |
| Loaded inline SVG 1x | 106.4 | 41.7 | 2.55× | 403.2 | 227.2 |
| Loaded inline SVG 2x | 224.3 | 59.0 | 3.80× | 742.6 | 389.0 |
| Scripted inline SVG 1x | 112.7 | 44.0 | 2.56× | 488.1 | 310.1 |
| Scripted inline SVG 2x | 241.3 | 58.5 | 4.12× | 945.7 | 592.4 |
| Loaded SVG use 1x | 40.6 | 22.1 | 1.84× | 169.2 | 109.8 |
| Loaded SVG use 2x | 67.7 | 29.8 | 2.27× | 296.2 | 162.8 |
| Scripted SVG use 1x | 37.1 | 21.2 | 1.75× | 182.3 | 118.2 |
| Scripted SVG use 2x | 62.4 | 28.0 | 2.23× | 282.7 | 188.4 |

Scroll time and page total both fell for every page in both pairs.
The geometric mean of the candidate/control total-time ratios was
0.677 across the six 2x pages and 0.717 across the six 1x pages.
No candidate scroll phase exceeded budget. The total number of phases
over budget went from 26 to 13 and from 21 to 14.

Loaded 2x HTML took longer in both comparisons to reach the load event
(407.4 to 449.6 ms median) and toggle the root class (262.3 to 281.6 ms).
Loaded 1x HTML picked up a text-edit budget flag in both pairs and a
removal flag in the second. The 2x HTML toggle, append, text and remove
phases all remained over budget in both modes. Investigate the layout,
snapshot and paint work those edits still perform. Native macOS frame
loss and input-to-present stalls need a separate window trace.

## Draw cost

Windows, parity profile, saved engine test binaries in control, candidate,
candidate, control order. The test renders a page with images, text,
links, a fixed bar and a sticky bar. Each result is a median across
seven offsets. The table shows the midpoint of the two runs per build.
The draw borrows the original list. This measures CPU time through draw
submission, excluding the test's reference copy, GPU completion, window
presentation and input latency.

| Rows | Commands | Control draw (ms) | Candidate draw (ms) | Speedup |
| ---: | ---: | ---: | ---: | ---: |
| 5,000 | 50,015 | 2.335 | 0.26 | 9.0× |
| 20,000 | 200,015 | 10.17 | 0.30 | 33.9× |

The candidate’s first draw was its slowest at both sizes. The two runs
took 1.22 and 1.06 ms at 5,000 rows, and 3.87 and 5.53 ms at 20,000 rows.
These are the draws that build the index. Returning to the top can reuse
that index. Initial unscrolled window draws do not build it.

## Correctness

* The scripted replay matched 31,614 elements, 13 action results, five
  frame captures and all 22,852 commands after expanding four batches
  back into 381 polygons. The loaded inline SVG and SVG use pages at
  2x also matched the control byte for byte at 1280 × 1500.
* The iframe test checks pixels while scrolling down and back up. The
  parent keeps its layout and the child keeps the same list. The bar
  stays fixed and content outside the frame is clipped.
* The GPU comparison checks text, overlapping backgrounds and images,
  fractional scroll, fixed and transformed content, and list replacement.
  The indexed frames matched the regular renderer byte for byte.
* The focused run passed 438 engine, nine DOM, four SVG and 17 renderer tests.
  Fourteen tests were ignored. The remaining renderer test,
  `gradient_bake_once_at_every_scroll_offset`, failed on both the new
  and pre-change renderer binaries. At offset zero 6,636 pixels differed
  by at most one channel level. The test uses two gradient commands
  and the unindexed draw path.
