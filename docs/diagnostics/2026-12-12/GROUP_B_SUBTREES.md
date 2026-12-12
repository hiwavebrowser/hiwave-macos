# Group B forced layout after local edits

Control commit `6ea924142` includes the [SVG and style cache changes](../2026-12-11/GROUP_B_STYLE.md).
This step addresses the next two geometry reads on the elements pages.

## What changes

After an insertion or text edit on a large page, a forced layout can save
one pre-layout tree for the next edit. It uses the existing per-view slot.
The size threshold is 1,024 elements in the preceding build. A text batch
can renew this snapshot. A removal consumes it. A separate tree, already
laid out, remains available for the existing end-of-task paint check.

* The next read must have a complete mutation log containing either up to
  256 text data replacements or one removal. Each write must account for
  one DOM generation. Moving a shadow link during a node data replacement
  previously incremented the generation a second time, even without a link.
* The other forced layout inputs must match, including fonts, media,
  images, control state and viewport. Shadow roots, active animation state,
  measured query containers and outstanding hidden style requests disqualify
  this path. The existing invalidation and subtree checks can still refuse.
  `RUSTKIT_FORCED_REUSE=off` disables the optimization.
* A batch of inline edits checks for split boxes against one index of the
  original tree. The earlier implementation walked the whole tree per edit.
* The full builder allocates element numbers even for some boxes a parent
  drops. A first prototype gave identical pixels but renumbered later
  elements. The saved subtree counts now include those gaps. A replacement
  preserves its original numbering interval. One removal can shrink the
  interval and shift the following IDs. Unexpected changes fall back.
* Layout boxes and the style memo share computed styles. Mutable access
  copies a shared style before changing it. This reduces snapshot cost
  while keeping the original tree independent of layout and paint edits.
  A snapshot still retains box metadata, selectors and child vectors.

## How to check

Use the headless engine tests in `forced_layout_reuse_tests` for the
subtree size, structural selector, wrapping, numbering and extra write
checks. The layout test `cloning_a_tree_shares_styles_until_a_box_is_edited`
checks style isolation. The diagnostics for a skipped unread data attribute
write now record the empty dirty set instead of the previous load's set.

For the generated 2x HTML replay, capture a frame initially and after each
root class toggle, SVG append, 100 text edits and subtree removal. Compare
those frames, the final display list and script results. In a separate run,
set `RUSTKIT_FORCED_REUSE=verify` and group the append and subsequent edits
into one script task. End once after the text edit and once after removal.
This compares each resulting layout with a full build, down to box fields
that cannot be checked from a screenshot.

## Focused replay results

All five frames and the final display list matched byte for byte. All
script values matched. Both full tree comparisons reported `verify:same`.
The first version of the snapshot copied every style and added about 85 ms
to the append action. The version sharing styles added 12 ms in this
replay. The paired suite below measures the whole page separately.

| Work | Elements before | Elements after | Build ms before | Build ms after | Forced read ms before | Forced read ms after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Append | 31,618 | 31,618 | 207.96 | 211.05 | 293.76 | 309.83 |
| Text | 31,618 | 104 | 209.80 | 6.43 | 267.80 | 87.99 |
| Remove | 31,585 | 142 | 213.58 | 8.24 | 273.49 | 66.41 |

Build time covers style and box construction. Forced read time includes
preparation, the snapshot when retained, and layout. The two smaller
builds still lay out the full tree in 44.59 and 47.13 ms. A separate
display list build and paint still follow.

## Tests on Windows

* Headless engine selection including forced layout, incremental layout,
  retained styles, invalidation, SVG, style memo and scroll tests passed
  383 cases with four ignored.
* The complete DOM library suite passed 128 with two ignored.
* The complete layout library suite passed 1,016 with 15 ignored and one
  failure. `a_run_longer_than_core_text_kerns_is_shaped_whole` measured
  6.2651367 against 7.2299805, identical to the earlier
  [Windows baseline](../2026-12-11/GROUP_B_LAYOUT.md).

## Census2x quick comparison

Build both revisions with `cargo build --locked --profile parity -p parity-capture`,
keep the executables separately and set `STRESS_SUITES` to the generated
suite directory. The control SHA-1 prefix was `52064c7f` and the candidate
was `961219de`.

```powershell
python tools/stress/run.py --suite census2x --engine hiwave-headless --ab target/b2-head.exe target/b3-head.exe --rounds 2 --out target/b3-runs --load-wait 120 --quick
```

Both alternating pairs passed load and clock checks on page set
`5835edd58c1d`, tree `8190505c377a`. All four runs completed 12/12 with
zero engine errors. Each run had three iterations per page. The values
below are medians of the two warm results per build, in milliseconds.

| Page | Control | Candidate | Reduction |
| --- | ---: | ---: | ---: |
| elements-load-1x | 1,296.5 | 1,021.1 | 21.2% |
| elements-script-1x | 2,206.1 | 1,988.3 | 9.9% |
| elements-load-2x | 2,699.8 | 2,097.9 | 22.3% |
| elements-script-2x | 4,702.8 | 4,216.0 | 10.4% |
| svg-inline-load-2x | 689.1 | 675.6 | 2.0% |
| svg-inline-script-2x | 952.3 | 941.0 | 1.2% |
| svg-use-load-2x | 225.7 | 221.9 | 1.7% |
| svg-use-script-2x | 268.1 | 263.4 | 1.8% |

The geometric mean of the six 2x time ratios was 0.9312 in round one
and 0.9311 in round two. Small differences on SVG workloads are
inconclusive. The 1x scripted SVG use page took 0.3% longer.

| 2x elements phase | Load before | Load after | Script before | Script after |
| --- | ---: | ---: | ---: | ---: |
| Toggle | 514.65 | 451.45 | 519.65 | 479.90 |
| Append | 521.15 | 492.53 | 511.75 | 521.50 |
| Text | 423.75 | 220.08 | 423.90 | 241.18 |
| Remove | 467.98 | 219.30 | 479.58 | 237.20 |
| Scroll | 185.15 | 178.68 | 243.30 | 233.40 |

Saving the snapshot has a cost. Scripted append took 1.9% longer.
Six pages still exceeded budgets in every run. The controls had 22 and
23 over-budget phases, the candidates 23 and 23. Candidate inline SVG
append triggered a warning on the scripted page in round one and the
load page in round two. The harness flagged scripted inline SVG 2x as
noisy throughout. These runs provide no native macOS frame counts or
comparison with Chrome.

## Next measurements

Toggle and append now dominate the HTML mutation costs. Measure whether
the class toggle can avoid reconstructing unaffected branches and whether
an insert can reuse already retained boxes without copying another tree.
Also profile full-tree layout and display list construction after a
localized edit. Both still exceed a single frame budget independently.
