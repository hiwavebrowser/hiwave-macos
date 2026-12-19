# Group C · Retaining text between display lists

The control is [Group B append](GROUP_B_APPEND.md) at `e40be92bf`.
Of 22,852 drawing commands after the elements-load-2x edits, 22,370
draw text. The previous cache saved the shaper's result but every display
list still copied the intermediate glyphs, projected advances and faces,
and rebuilt the final glyph run.

## Group B cutoff

The first root class write has no saved pre-layout tree. A declaration
alone is insufficient evidence that the published boxes are still valid.
The root class tests cover mixed width and colour writes, CSSOM edits
and selectors that read the class attribute. Keeping a second whole tree
from load would also cost memory on pages that never change class.

I tested borrowing literal CSS values during the cascade. In five
alternating pairs the median style and box build fell from 223.7 to
219.6 ms, but the complete toggle relayout went from 406.6 to 409.1 ms.
I dropped the change. The first toggle still needs a way to identify
affected elements and check their prior styles without retaining another
whole tree. It still seeds the snapshot used for the next append.

## What changed

The existing per-view cache now stores the parts of a text command that
do not depend on placement. It keeps the advances and character faces,
shares the immutable glyph run with the display list, and discards the
intermediate shape. The complete key includes justification spacing and
the web font generation. Memory for the retained vectors and run counts
against the existing shared budget. The renderer still uses current
positions, colours, decoration, selection, caret and ellipsis.

The painter streams wrapped lines and moves text into commands. It skips
building child paint order for leaves and handles a single ordinary text
child directly inside its parent's clips. Transforms, filters, stacking
records, sticky rules and non-visible overflow keep the general path.
Hit testing builds missing orders on demand.

## Focused Windows headless replay

Four alternating pairs used the generated elements-load-2x page at
1280 × 800. Each replay captured the initial frame, root class toggle,
five-node SVG fragment append, 100 text edits and marked subtree removal.
All five frames and the final display list matched byte for byte across
the eight runs. Script return values and action statuses matched too.

| Display list construction | Control median (ms) | Candidate median (ms) | Reduction |
| --- | ---: | ---: | ---: |
| Initial | 80.55 | 64.85 | 19.5% |
| Toggle | 65.40 | 42.50 | 35.0% |
| Append | 68.15 | 43.75 | 35.8% |
| Text | 66.35 | 43.60 | 34.3% |
| Removal | 68.70 | 46.10 | 32.9% |

These are stage times. The display list still walks the page. The next
measurement should split traversal, command emission and resource
expansion before choosing which stretches of commands to retain.
Windows headless runs do not measure native macOS dropped frames.

## Census2x quick comparison

Build each binary with `cargo build --locked --profile parity -p parity-capture`.
The control SHA-1 starts with `3111d1fc` and the candidate with `8a8f6de1`.
With `STRESS_SUITES` pointing to the generated suite directory, run

```powershell
python tools/stress/run.py --suite census2x --engine hiwave-headless --ab target/b4-head.exe target/c2.exe --rounds 2 --out target/c2-verified --load-wait 120 --quick
```

Both alternating pairs passed load and clock checks on page set
`5835edd58c1d`, tree `8190505c377a`. Each run completed all 12 pages
with three iterations per page and zero engine errors. The table uses
medians of the two warm results per build.

| Page | Control (ms) | Candidate (ms) | Time saved |
| --- | ---: | ---: | ---: |
| elements-load-1x | 865.3 | 787.6 | 9.0% |
| elements-script-1x | 1,762.6 | 1,679.4 | 4.7% |
| elements-load-2x | 1,758.7 | 1,585.6 | 9.8% |
| elements-script-2x | 3,698.6 | 3,579.2 | 3.2% |
| svg-inline-load-2x | 668.8 | 662.3 | 1.0% |
| svg-inline-script-2x | 920.3 | 910.2 | 1.1% |
| svg-use-load-2x | 217.0 | 218.0 | −0.5% |
| svg-use-script-2x | 254.4 | 250.2 | 1.6% |

| Elements 2x phase (ms) | Load before | Load after | Script before | Script after |
| --- | ---: | ---: | ---: | ---: |
| Toggle | 427.23 | 386.75 | 450.30 | 406.20 |
| Append | 221.85 | 191.60 | 243.05 | 205.63 |
| Text | 206.50 | 174.35 | 219.48 | 185.45 |
| Remove | 215.10 | 182.80 | 229.55 | 192.45 |
| Scroll | 176.33 | 163.85 | 226.45 | 212.25 |

The geometric mean of the six 2x time ratios fell by 2.8%. The control
had 22 and 23 phases over budget. Both candidate runs had 17. The five
consistent improvements against budget were append, text and removal on
elements-load-1x and text and removal on elements-script-1x. The five
phases in the table are still over budget on both elements 2x pages.
The harness flagged svg-inline-script-2x as noisy in every run.
The largest page slowdown was svg-use-script-1x, up 2.6% from 152.25 to
156.20 ms. Two pairs do not establish a trend for small SVG changes.

On elements-script-2x, generation and DOM construction together took
about 2,266 ms of the candidate's 3,579 ms. They took about 2,206 ms in
the control. These phases account for most of the remaining scripted
page time and warrant separate profiling from the display list.

## Correctness checks

The focused replay with `RUSTKIT_TEXT_PASS_MEMO=verify` recomputed cache
hits. It matched all five control frames and the final list. Two new
tests check reuse across colour changes, distinct justification spacing,
the single-child path against a regular stacking walk, clipped hit tests,
selection and caret. Both passed. The layout suite had 1,019 passes and
15 ignored tests. The Windows failure in
`a_run_longer_than_core_text_kerns_is_shaped_whole` matched Group B
with the same 6.2651367 and 7.2299805 values.

The selected headless engine tests passed 322 with three ignored. They
cover root class changes, script restyles, selection, forced and incremental
layout, sticky scrolling, transforms and invalidation. After local cleanup
of the decoration expression and comments, a fresh build (`f4e79b5d`)
also matched all control frames and the display list in verification mode.
