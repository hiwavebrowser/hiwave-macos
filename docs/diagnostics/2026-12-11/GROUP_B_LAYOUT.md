# Group B layout investigation

Baseline `c5740a5b3` includes Group A and window-thread scrolling. These
checks use the Windows parity build of parity-capture. The timing harness
uses the same Census2x suite as [Group A](GROUP_A_SCROLL.md).

## Where the time went

On the 2x HTML load page, all nine forced reads across append, text and
removal in three iterations reported `forced_reuse=hit` at the following
relayout. That relayout recorded zero build and layout time. The first
layout itself was expensive. A diagnostic run under load recorded 664–712 ms
in layout and 253–282 ms building the tree per forced read. The class toggle
also ran a full layout on its first write.

The block layout cache walked each subtree to fingerprint its inputs, copied
its descendants' output fields including text lines, and discarded the
records at the end of the root pass. In a chain of ordinary blocks each
ancestor copied the same descendants. The cache got no second visit on
which to reuse that work.

## Change

The layout root starts in single-pass mode. An ordinary in-flow child
inherits it unless float clearance can trigger another measurement.
Single-pass blocks go straight to child layout. A flex or grid container
still runs its existing measurement and item passes with caching available
throughout their subtrees. Other callers, including table cells and inline
wrapping, retain the previous cache policy.

This leaves invalidation, script observability, geometry publication and
painting unchanged. A geometry read can still rebuild the entire tree.

## Correctness checks

* The new tests count zero cache stores and lookups for 32 nested ordinary
  blocks, require cache hits in flex inside ordinary wrappers, and compare
  forced geometry reads and paint commands with caching off after a class
  toggle, append, text edit and removal.
* A separate capture used the generated 2x HTML page with the benchmark
  driver removed. Actions toggled the root class, appended a paragraph,
  edited the 100 legend texts, and removed the marked subtree. All five
  1280 × 800 frames, the final layout JSON and the final display-list JSON
  were byte-identical to the pushed build. The four body heights matched at
  40,957, 40,977, 40,977 and 40,959 CSS pixels.
* The selected engine suite passed 151 tests with two ignored.
* Both versions of the complete layout library suite passed 1,015 tests
  with 15 ignored. The same Windows failure occurred on both, in
  `a_run_longer_than_core_text_kerns_is_shaped_whole`. Both measured
  6.2651367 against an expected 7.2299805.

## Census2x quick results

Two rounds ran in alternating order on page set `5835edd58c1d`, tree
`8190505c377a`, with three iterations per page. All four runs completed
12/12 with zero engine errors. The first candidate run exceeded the host
load threshold. The table uses only the second pair, which passed both
load and clock checks. Warm time is in milliseconds.

| Case | Pushed build | Group B | Time saved |
| --- | ---: | ---: | ---: |
| elements-load-1x | 2,854.5 | 1,548.0 | 45.8% |
| elements-script-1x | 3,533.3 | 2,453.2 | 30.6% |
| elements-load-2x | 6,361.6 | 3,189.7 | 49.9% |
| elements-script-2x | 7,892.1 | 5,251.6 | 33.5% |
| svg-inline-load-2x | 711.4 | 699.2 | 1.7% |
| svg-inline-script-2x | 969.2 | 961.6 | 0.8% |
| svg-use-load-2x | 234.2 | 230.8 | 1.5% |
| svg-use-script-2x | 275.9 | 270.0 | 2.1% |

The geometric mean of the six 2x candidate/baseline time ratios was
0.8244, a 17.6% reduction. Treat the small SVG movements as inconclusive.
The harness flagged svg-inline-script-2x as noisy. There was no matching
Chrome reference or native window measurement.

| 2x HTML load phase | Pushed build ms | Group B ms |
| --- | ---: | ---: |
| Toggle class | 1,189.55 | 558.55 |
| Append subtree | 1,466.40 | 840.55 |
| Edit text | 1,135.25 | 503.10 |
| Remove subtree | 1,137.90 | 494.15 |
| Ten scripted scroll steps | 189.40 | 185.45 |

The four mutations together went from 4,929 to 2,396 ms on elements-load-2x
and from 5,117 to 2,474 ms on elements-script-2x. Six cases still exceeded
at least one phase budget.

To repeat, build `parity-capture` with `--locked --profile parity` on each
revision, keep the two executables separately, and set `STRESS_SUITES` to
the directory containing the generated suite. The measured binaries had
SHA-1 prefixes `db57ab12` and `8dbd635d`.

```powershell
python tools/stress/run.py --suite census2x --engine hiwave-headless --ab target/group-b-base.exe target/group-b-head.exe --rounds 2 --out target/group-b-runs --load-wait 120 --quick
```

## Next work

Profile style and box construction on the three forced reads. The candidate
capture spent 268–281 ms building each tree and 45–49 ms laying it out.
Compare the existing retained-style and subtree-splice verification paths
against a full build. Check inherited styles, structural selectors, and
changes to surrounding text flow before allowing any new reuse. Separately
measure why append still costs roughly 330 ms more than the text edit.
