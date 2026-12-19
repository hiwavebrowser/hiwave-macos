# Group C · First root class change

The [script and DOM control](GROUP_C_SCRIPT.md) at `02ac3dc79` can
answer a geometry read after a colour-only root class change from the
published layout. The first paint after that read still builds the
whole page. The control's within-build style sharing found only 214 hits
on the 31,614-element page.

## What the engine reuses

* The stylesheet index identifies pages where the only nonlocal
  selectors are class descendants such as `.dark .label`. An ancestor
  without a required class contributes nothing to these matches. The
  walk borrows the existing chain in that case and skips sibling
  records. It still counts tags for `:nth-of-type` in selector paths.
* A published build can retain references to ordinary box styles,
  text styles and element identities. It keeps at most 65,536 styles
  and 65,536 identities and discards the snapshot on small pages
  (fewer than 1,024 identities). No additional box tree is kept on load.
* Only the next relayout can take the snapshot. The dirty set must
  identify a paint-only change to the document element. Its class must
  differ, the mutation generation must have advanced by exactly one,
  and the remaining forced-layout inputs must agree. Selector paths
  below body do not contain the root class. Elements that report an id
  still compute their full structural path for descendants.
* Elements potentially selected by a descendant rule and children of
  changed parents run the cascade. Reuse resumes under a parent whose
  computed style matches the saved style. This also protects inherited
  text properties. The walk still constructs boxes, numbers them,
  keeps the tree for later local edits, runs layout and paints.
* Shadow trees, container-query walks, traced styles, competing style
  memos, unrecognized selector forms and forced-reuse verification
  keep the ordinary walk. Animation state and any unmatched view or
  document input invalidate reuse.

## Reproduction

Build each revision on Windows with the same parity profile. Save the
executables as `target/c5-final.exe` and `target/c6-final.exe`.

```powershell
$env:CARGO_TARGET_DIR = 'target/group-a'
cargo build --locked --profile parity -p parity-capture
node tests/stress/census2x/generate.js --out target/c3-pages
python docs/diagnostics/2026-12-12/scripted_replay.py target/c3-pages target/c5-final.exe target/c6-final.exe
cargo test --locked --profile parity -p rustkit-engine --features headless --lib -- root_theme --test-threads=4
```

Use the [five-frame load replay](GROUP_C_COMMANDS.md#reproducing-the-replay)
with the two saved builds. Look for `Root styles` and `Forced read builds
the tree` with `RUST_LOG=rustkit_engine=info`. Reverse the order on even
rounds. For the quick suite, set `STRESS_SUITES` to the directory
containing the pinned Census2x checkout.

```powershell
python tools/stress/run.py --suite census2x --engine hiwave-headless --ab target/c5-final.exe target/c6-final.exe --rounds 2 --out target/c6-verified --load-wait 120 --quick
```

## Replay results

The SHA-1 prefixes were `f39105a2` for the control and `f31b5995` for
the candidate. Four alternating pairs on elements-load-2x matched all
five frame files and the final display list byte for byte, as well as
action statuses and script values. In every candidate run the new walk
reused 19,145 element styles and 16,352 text styles. It kept the smaller
builds for the next three forced reads. These visited 5, 104 and 142
elements respectively, each in one layout pass, on both builds.

| Replay median | Control (ms) | Candidate (ms) | Time change |
| --- | ---: | ---: | ---: |
| Initial relayout | 488.65 | 496.10 | +1.5% |
| Initial style and box build | 209.25 | 210.00 | +0.4% |
| Initial layout | 161.60 | 198.00 | +22.5% |
| Toggle style and box build | 220.70 | 112.65 | −49.0% |
| Toggle layout | 55.35 | 49.80 | −10.0% |
| Toggle display list | 28.10 | 26.40 | −6.0% |
| Toggle relayout | 388.20 | 239.70 | −38.3% |
| Append | 170.20 | 172.50 | +1.4% |
| Text | 160.50 | 160.40 | −0.1% |
| Removal | 183.35 | 157.75 | −14.0% |
| Four edits | 910.35 | 750.95 | −17.5% |
| Initial relayout and four edits | 1,399.00 | 1,247.05 | −10.9% |

Edit spans combine the forced layout in the script, if any, with
relayout. Totals sum spans within a replay before taking the median.
All four pairs improved the toggle and the five-frame total. The
initial relayout went in both directions. Peak process working set
sampled every 100 ms rose from 955.2 to 962.8 MiB at the median.
These samples include the capture harness.

The scripted replay matched 31,614 elements, 13 action results, all
frames and the display list. A separate run with
`RUSTKIT_FORCED_REUSE=verify` disabled the snapshot and reported
`verify:same` on the three forced reads. The headless engine selection
passed 618 tests with eight ignored. New tests compare the saved tree
with a fresh build, check inheritance across an overriding parent,
exercise an extra mutation outside the bindings log and check that
sibling and child combinators keep the full walk.

## Census2x quick results

All four Windows headless runs completed 12 of 12 pages with valid load
and clock checks and zero engine errors. The page set was `5835edd58c1d`,
tree `8190505c377a`. Each run used three iterations per page. Times are
the medians of two warm results per binary in control, candidate,
candidate, control order.

| Page | Control (ms) | Candidate (ms) | Time change |
| --- | ---: | ---: | ---: |
| elements-load-1x | 900.6 | 818.2 | −9.1% |
| elements-load-2x | 1,904.5 | 1,705.1 | −10.5% |
| elements-script-1x | 1,565.0 | 1,615.5 | +3.2% |
| elements-script-2x | 3,762.8 | 3,567.8 | −5.2% |
| svg-inline-load-1x | 424.4 | 415.0 | −2.2% |
| svg-inline-load-2x | 830.1 | 818.1 | −1.4% |
| svg-inline-script-1x | 524.1 | 496.1 | −5.3% |
| svg-inline-script-2x | 1,006.8 | 1,021.7 | +1.5% |
| svg-use-load-1x | 158.8 | 155.4 | −2.2% |
| svg-use-load-2x | 262.9 | 245.7 | −6.5% |
| svg-use-script-1x | 173.5 | 184.0 | +6.0% |
| svg-use-script-2x | 287.4 | 293.9 | +2.3% |

The geometric mean of the six 2x time ratios fell 3.4%. This is a local
comparison. The quick harness emitted no official score. Both candidate
HTML 2x pages were flagged noisy in the first pair. Each 2x HTML total
and toggle improved in both pairs. Scroll took longer in both pairs.

| HTML 2x phase | Load before (ms) | Load after (ms) | Script before (ms) | Script after (ms) |
| --- | ---: | ---: | ---: | ---: |
| Toggle | 473.5 | 313.1 | 499.3 | 336.7 |
| Append | 241.7 | 230.2 | 263.8 | 246.3 |
| Text | 205.2 | 205.7 | 231.9 | 228.6 |
| Removal | 214.4 | 207.3 | 229.2 | 242.2 |
| Scroll | 195.1 | 206.6 | 266.8 | 290.2 |

All ten phases above exceeded budget throughout. Over-budget counts for
the suite moved from 29 to 25 and 29 to 28. The scripted inline SVG 1x
scroll and 2x text edit cleared their budgets in both pairs, with noise
flags on those pages.

### HTML-only repeat

Add `--only elements-load-2x --only elements-script-2x` and change
the output directory to `target/c6-html`. Both pairs passed load and
clock checks with no engine errors or noise flags. All ten interaction
phases still exceeded budget.

| 2x median | Control (ms) | Candidate (ms) | Time change |
| --- | ---: | ---: | ---: |
| Loaded HTML total | 1,779.3 | 1,615.7 | −9.2% |
| Loaded HTML toggle | 420.1 | 290.4 | −30.9% |
| Loaded HTML scroll | 193.1 | 207.7 | +7.5% |
| Scripted HTML total | 3,163.9 | 3,103.9 | −1.9% |
| Scripted HTML toggle | 422.5 | 316.3 | −25.1% |
| Scripted HTML scroll | 251.8 | 235.2 | −6.6% |

The class change and both HTML totals improved in every pair across
both comparisons. Loaded HTML scroll regressed in all four pairs.
The scripted scroll result reversed direction in the repeat. Generation
and detached construction together took about 71 ms longer on the
scripted repeat, reducing the overall saving.

## Next investigation

Trace the ten loaded-page scroll steps after the edits. Separate view
updates, display-list preparation, rendering and time waiting for the
next frame. The style snapshot has been consumed by then. These results
do not isolate the cause of the slowdown. Check native macOS missed
frames and input-to-present latency separately. Windows headless phase
times cannot establish either.
