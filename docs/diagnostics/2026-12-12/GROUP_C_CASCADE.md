# Group C · Less work during the first style rebuild

The control is [Group C text commands](GROUP_C_COMMANDS.md) at
`262233d55`. On the first root class change a geometry read can already
use the published layout. The subsequent paint still needs to establish
that all relevant styles and boxes agree with that layout. The engine
has no saved pre-layout tree at this point. It still performs the build
and saves the result for subsequent writes.

## Changes

* Build the ancestor filter on the first complex selector. A nested
  selector may test a suffix of the ancestor chain. Only the full chain
  can initialize the filter, and each nested cascade restores the outer
  filter on exit.
* Skip child ancestor chains on elements with no element children.
  Shadow hosts keep the chain for host selectors and slot assignment.
  Skip empty rule buckets and borrow tags already in ASCII lowercase.
* Join adjacent text boxes in place, keeping the source positions of
  collapsed spaces. Reuse untransformed strings. Reserve space for small
  child lists when the first child is included and release spare capacity
  after joining. An earlier version kept about 40 MiB more memory in the
  replay because a one-child list often had room for four boxes.

## Five-frame replay

Run the [saved replay](GROUP_C_COMMANDS.md#reproducing-the-replay) with
`c3-final` and `c4-final`, reversing their order on even rounds. Six
pairs on Windows matched the initial frame, all four edited frames, the
final display list, action statuses and script values. The subsequent
forced reads built 5, 104 and 142 elements respectively in all six
candidate runs. Each needed one layout pass.

| Median time | Control (ms) | Candidate (ms) | Time saved | Faster pairs |
| --- | ---: | ---: | ---: | ---: |
| Initial style and box build | 310.35 | 215.30 | 30.6% | 6/6 |
| Toggle style and box build | 244.75 | 214.75 | 12.3% | 4/6 |
| Both builds combined | 549.15 | 445.50 | 18.9% | 6/6 |
| Initial relayout | 578.30 | 508.55 | 12.1% | 6/6 |
| Toggle relayout | 400.90 | 382.40 | 4.6% | 4/6 |
| Four edit relayouts | 612.40 | 591.95 | 3.3% | 5/6 |
| All five relayouts | 1,189.10 | 1,095.45 | 7.9% | 6/6 |

Combined times sum spans within a replay before taking the median.
The relayout spans exclude forced geometry reads during script execution.
Median process peak working set sampled every 120 ms was 956.7 MiB for
the control and 955.1 MiB for the candidate. This measurement includes
the capture harness. It is too close to establish a memory saving.

## Regression coverage

The selected headless engine tests passed 528 with six ignored. The
selection includes all 27 rule prefilter tests, previously gated on
macOS. New assertions check lazy construction, restoration after a nested
cascade, a suffix lookup before the full chain, and character offsets
after merging three text nodes around comments. The tests also cover
shadow trees, slot assignment, selection, style sharing, root class
changes, forced layout reuse, sticky scrolling and transforms.

```powershell
cargo test --locked --profile parity -p rustkit-engine --features headless --lib -- rule_prefilter_tests style_share_tests windows_a_leg_pins rule_index_part_tests html_element_ancestor_tests ancestor_attribute is_complex_selector_tests text_transform_layout_tests selector_is_escape_tests pseudo_list_base_tests shadow_tree_tests block_in_inline_tests selection_tests root_class_paint_tests script_restyle_tests restyle_invalidation_tests forced_layout_reuse_tests forced_subtree_build_tests paint_style_read_tests incremental_layout_tests retained_style_tests box_splice_style_tests hover_restyle_tests sticky_scroll_tests transform_rect_tests
```

## Census2x quick comparison

Build with `cargo build --locked --profile parity -p parity-capture` and
save each executable separately. On Windows the SHA-1 prefixes were
`a33fbc6e` for the control and `3f2057e7` for the candidate. With
`STRESS_SUITES` set to the suite directory, run

```powershell
python tools/stress/run.py --suite census2x --engine hiwave-headless --ab target/c3-final.exe target/c4-final.exe --rounds 2 --out target/c4-verified --load-wait 120 --quick
```

All four runs completed 12/12 pages with zero engine errors and passed
the load and clock checks. The page set was `5835edd58c1d`, tree
`8190505c377a`. Each run used three iterations per page. Times below
are the medians of two warm results per binary.

| Page | Control (ms) | Candidate (ms) | Time change |
| --- | ---: | ---: | ---: |
| elements-load-1x | 953.7 | 890.2 | −6.7% |
| elements-script-1x | 2,339.9 | 2,255.5 | −3.6% |
| elements-load-2x | 2,033.8 | 1,910.8 | −6.0% |
| elements-script-2x | 5,074.8 | 4,810.5 | −5.2% |
| svg-inline-load-2x | 827.0 | 821.5 | −0.7% |
| svg-inline-script-2x | 1,182.3 | 1,135.3 | −4.0% |
| svg-use-load-2x | 262.1 | 245.3 | −6.4% |
| svg-use-script-2x | 303.9 | 320.0 | +5.3% |

The geometric mean of the six 2x time ratios fell 2.9%. Both pairs
improved both 2x HTML pages and their root toggles. The candidate
elements-load-2x totals varied from 1,812.3 to 2,009.4 ms. The harness
flagged neither 2x HTML page as noisy. On svg-use-script-2x the first
pair went from 306 to 338 ms with noise flags on both runs. The second
went from 301.85 to 301.95 ms. Recheck this page before drawing a
conclusion about the slowdown.

| HTML 2x phase | Load before (ms) | Load after (ms) | Script before (ms) | Script after (ms) |
| --- | ---: | ---: | ---: | ---: |
| Toggle | 513.6 | 466.0 | 543.6 | 480.0 |
| Append | 232.5 | 203.1 | 260.6 | 237.8 |
| Text | 191.0 | 212.4 | 243.3 | 226.3 |
| Removal | 207.5 | 220.3 | 233.5 | 220.5 |
| Scroll | 197.5 | 215.5 | 272.9 | 259.2 |

Over-budget phase counts across all pages went from 29 and 30 to 26
and 26. Only the text mutation on svg-inline-script-2x cleared its
budget in both pairs, and that page was noisy in every run. All ten
phases in the HTML table still exceeded budget. Generation and detached
fragment construction accounted for about 3,252 ms of scripted HTML
time. Generation alone fell 153 ms before attachment, so the total
change cannot be attributed entirely to the cascade.

The next target for first-toggle latency is to limit which elements
recascade when an ancestor changes class, while preserving inherited
values and the saved tree for later edits. Native macOS frame loss and
input-to-present stalls remain unmeasured in these Windows runs.
