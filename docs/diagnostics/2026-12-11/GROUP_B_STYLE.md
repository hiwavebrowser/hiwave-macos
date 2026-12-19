# Census2x Group B follow-up on style work

The control is `42ada653d`, the [single-pass layout change](GROUP_B_LAYOUT.md).
These measurements use the Windows headless engine. The macOS window
scroll measurements in [Group A](GROUP_A_SCROLL.md) remain separate.

## Why append cost more than text

The elements workload appends a span containing an inline SVG and three
paths. Reading the body height forces layout. Reading the last path's
geometry then asks for style that the layout never needed, since the SVG
itself owns the box. A focused replay of this sequence visited 31,618
elements again for the style read alone. The previous optimization for SVG
descendants could only use the last painted layout, which predates the append.

The engine now checks the saved forced layout with the same input stamp
and animation checks used before paint. With a match it can get the current
boxes from that layout and restyle the requested SVG down its ancestor
path. A pending layout write, queued control values, other hidden content,
a missing or stale tree, or a missed SVG root still takes the full path.
The task can still reuse the tree for paint.

## When style sharing costs more than it saves

On the forced layout after append, both selector matching and computed
style sharing recorded 689 hits and 30,928 misses. The original build
allocated keys, ancestor chains and copies of the computed styles for
almost every element. In a diagnostic replay the forced text layout took
364 ms with both caches, 295 ms with only style sharing and 254 ms with
sharing off. These are individual samples used to choose what to test.

The two caches now measure their hit rates separately on each build.
Fewer than 64 hits in 512 probes pauses that cache for 2,048 eligible
elements before sampling again. These are tuning choices. A skipped
parent gets a unique identity so children can resume sharing safely.
`RUSTKIT_STYLE_SHARE=verify` still probes every eligible element.

## Correctness and focused replay

* The selected headless engine tests passed 249 cases with three ignored.
  The new tests cover a style change between the two reads and the switch
  from unique elements to repeated children under different ancestors.
* The replay used the generated 2x elements HTML with the benchmark scripts
  removed. It toggled the root class, appended the generator's extra nodes,
  edited 100 text nodes, then removed the marked subtree. It read the last
  path's fill as well as the geometry on append.
* The initial frame, all four post-mutation frames and the final display
  list matched the control byte for byte. Body heights matched at 40,957,
  40,986, 40,986 and 40,968 CSS pixels. The path measured 11 CSS pixels
  high and returned `rgb(0, 0, 0)` in both builds.

| Work in a single instrumented replay | Control ms | Candidate ms |
| --- | ---: | ---: |
| Build style and boxes for append | 270.98 | 215.09 |
| Additional style read for the SVG | 278.88 | 3.21 |
| Build style and boxes for text | 277.77 | 209.04 |
| Build style and boxes for removal | 274.75 | 216.28 |

Each cache skipped 24,576 probes on the append layout. Misses fell
from 30,928 to 6,827, with hits falling from 689 to 214. The layout
pass itself still took 45–49 ms after each build.

## Census2x quick comparison

Two alternating rounds ran three iterations per page on set `5835edd58c1d`,
tree `8190505c377a`. All four runs completed 12/12 with zero engine errors.
The first candidate exceeded the host load limit (5.12). The table uses
only round two, candidate first, with load 0.96 and valid clocks on both
arms. Times are warm milliseconds.

| Case | Control | Candidate | Reduction |
| --- | ---: | ---: | ---: |
| elements-load-1x | 1,496.4 | 1,273.8 | 14.9% |
| elements-script-1x | 2,491.5 | 2,242.4 | 10.0% |
| elements-load-2x | 3,090.3 | 2,704.5 | 12.5% |
| elements-script-2x | 5,264.4 | 4,763.4 | 9.5% |
| svg-inline-load-2x | 723.0 | 687.4 | 4.9% |
| svg-inline-script-2x | 974.5 | 951.8 | 2.3% |
| svg-use-load-2x | 274.9 | 233.2 | 15.2% |
| svg-use-script-2x | 319.4 | 273.8 | 14.3% |

The geometric mean of the six 2x time ratios was 0.9008. Treat this as a
single-pair estimate. The SVG use controls varied considerably between
rounds and the harness marked svg-inline-script-2x noisy in both arms.
The number of over-budget phases fell from 26 to 22 across the same six
pages. No Chrome score or native missed-frame measurement was available.

| 2x workload | Append before | Append after | Scroll before | Scroll after |
| --- | ---: | ---: | ---: | ---: |
| elements-load | 799.00 | 526.40 | 184.50 | 183.85 |
| elements-script | 850.60 | 527.85 | 244.10 | 247.25 |

Both inline SVG 2x append phases came under budget, from 107.95 to
93.70 ms for load and 111.75 to 98.05 ms for script. Scrolling on the
elements pages changed little.

To repeat, build both parity-capture binaries with `--locked --profile parity`
and set `STRESS_SUITES` to the generated suite directory. The measured
control and candidate SHA-1 prefixes were `8dbd635d` and `52064c7f`.

```powershell
python tools/stress/run.py --suite census2x --engine hiwave-headless --ab target/group-b-head.exe target/b2-head.exe --rounds 2 --out target/b2-runs --load-wait 120 --quick
```

## Next work

Each text edit and removal still builds nearly 32,000 elements. Profile the
cost of finding affected nodes and copying retained boxes before enabling
subtree reuse. The existing `boxes-verify` diagnostic took over 12 seconds
per forced layout here, including verification. Measure its components
separately. For scripted 2x, generation and DOM construction together also
accounted for 2.37 seconds of the candidate's 4.76 seconds.
