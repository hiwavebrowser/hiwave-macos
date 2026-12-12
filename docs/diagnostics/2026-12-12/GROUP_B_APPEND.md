# Group B append after a root class change

Control `c979c9c36` already [reuses pre-layout trees for text and removal](GROUP_B_SUBTREES.md).
The first paint-only class toggle has no saved tree for comparison. It
builds the whole page and keeps the result before layout. Previously, the
next append discarded this copy and rebuilt the page again.

## Reuse conditions

The engine records the input stamp and subtree element counts alongside a
large tree the paint path already keeps. A geometry read can use that tree
when the log and DOM generation account for the writes and all other inputs
still match. Moving one child out of a document fragment accounts for one
extra unlink in the DOM generation.

The narrow append path requires a single new branch at the end of a
nonempty block. Earlier writes must belong to that branch or the fragment
that carried it. Invalidation must be local, with no positional selectors
or `:has()`. Existing children must correspond to the same block boxes in
order. The engine rejects a change to the selector of a formerly unique
sibling, a later numbered box, a split inline, or an unexpected root.
It still lays out the complete page and checks reuse again at paint time.

The new branch starts at the end of the parent's original numbering
interval. That includes gaps from boxes the builder discarded. The
ancestor counts advance so later edits can reuse the result.

Snapshots now share element identities including deep selector strings.
Renaming or renumbering a box detaches the identity before writing. For
Rust callers the public `LayoutBox.identity` field now contains an
`Arc<ElementIdentity>` in place of a `Box<ElementIdentity>`. The
`identity()` accessor still returns a borrowed identity.

## Verification

The focused replay used the generated elements-load-2x page, a root
class toggle, the generator's five-node fragment, 100 text changes and
the marked subtree removal. The initial frame and four post-edit frames
matched the control byte for byte. The final display list and script
results also matched.

| Edit | Elements before | Elements after | Style and box build before (ms) | After (ms) | Forced read before (ms) | After (ms) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Append | 31,618 | 5 | 214.62 | 5.54 | 313.73 | 76.04 |
| Text | 104 | 104 | 6.91 | 6.65 | 91.35 | 74.99 |
| Removal | 142 | 142 | 9.44 | 13.54 | 69.60 | 70.87 |

These are single diagnostic samples. The new append still spent 42.59 ms
in layout. The five visited elements include ancestors of the new branch.
SVG descendants do not each get a separate layout box.

With `RUSTKIT_FORCED_REUSE=verify`, the append layout matched a full build.
Two additional replays grouped the edits into a single script task to keep
the saved tree through subsequent edits. Both replays used the smaller
build on every edit and reported `verify:same`, including element IDs.

The selected headless engine suite passed 386 tests with four ignored.
The layout suite passed 1,017 tests with 15 ignored. The same Windows
failure as on the control remained in
`a_run_longer_than_core_text_kerns_is_shaped_whole`, with 6.2651367
measured against 7.2299805.

## Census2x quick comparison

Build the control and candidate with `cargo build --locked --profile parity -p parity-capture`.
Keep both binaries and set `STRESS_SUITES` to the generated suite directory.
The measured binaries had SHA-1 prefixes `961219de` and `3111d1fc`.

```powershell
python tools/stress/run.py --suite census2x --engine hiwave-headless --ab target/b3-head.exe target/b4-head.exe --rounds 2 --out target/b4-runs --load-wait 120 --quick
```

Both alternating pairs passed load and clock checks on page set
`5835edd58c1d`, tree `8190505c377a`. Each run completed 12/12 pages
with three iterations per page and zero engine errors. Times are medians
of the two warm results per build, in milliseconds.

| Page | Control | Candidate | Time saved |
| --- | ---: | ---: | ---: |
| elements-load-1x | 992.2 | 863.7 | 13.0% |
| elements-script-1x | 1,899.4 | 1,745.0 | 8.1% |
| elements-load-2x | 2,020.7 | 1,764.0 | 12.7% |
| elements-script-2x | 4,031.8 | 3,701.9 | 8.2% |
| svg-inline-load-2x | 668.2 | 663.0 | 0.8% |
| svg-inline-script-2x | 922.8 | 914.0 | 1.0% |
| svg-use-load-2x | 216.8 | 215.2 | 0.7% |
| svg-use-script-2x | 257.3 | 255.8 | 0.6% |

| Elements 2x phase | Load before | Load after | Script before | Script after |
| --- | ---: | ---: | ---: | ---: |
| Toggle | 436.80 | 426.75 | 454.20 | 445.50 |
| Append | 466.95 | 228.50 | 504.10 | 241.35 |
| Text | 210.50 | 207.63 | 228.85 | 217.00 |
| Remove | 212.20 | 217.83 | 227.18 | 225.60 |
| Scroll | 175.20 | 173.55 | 226.15 | 225.83 |

The geometric mean across six 2x time ratios was 0.9589, a 4.1% reduction.
Append improved 51.1% on load and 52.1% on script. Load removal took 2.7%
longer and inline SVG load scroll took 2.8% longer. Small differences
need more runs. The harness flagged scripted inline SVG 2x as noisy in
every run. All four runs had 22 over-budget phases across six pages.
These Windows headless timings do not measure macOS missed frames or
provide a Chrome score.

## Remaining cost

The first class toggle still rebuilds the document. It takes about twice
as long as the other three mutations. Profile how much of that walk can
be avoided for pure color changes, especially below elements that override
the inherited color. Check computed values, SVG paint, pseudo-elements,
and selectors that read the class attribute against a full build.
