# Group C · HTML changes during scrolling

## What we could reproduce

The field report described eBay lag and many `rustkit_engine::wgate`
warnings. It did not include a trace. The experiments below use local
Windows headless builds and the pinned Census2x HTML. They measure
engine work. Window event delivery, presentation, network activity and
eBay's actual scripts remain unmeasured.

I first repeated the earlier comparison of `9e9227770` and `261a05d8d`
four times per build, interleaving the two builds. The first relayout
of the same static document took 454 and 464 ms at the median. The
ranges overlapped considerably (411–540 and 417–573 ms). The median
style and box build and layout stages were each faster on the latter
build. I could not pin the earlier loading regression to one change.
The scroll index is deferred until a scrolled frame. The test adds its
SVG after the first class toggle.

The class toggle took 243 and 258 ms in the same comparison. Both
versions reused 19,145 element styles and 16,352 text styles but still
ran a 50–52 ms layout. There was no saved pre-layout tree for the first
root class change. The engine constructed all the boxes, saved a copy
and laid out the entire document before painting. That longstanding
cost was large enough to target even though it predates the regression.

## Changes

* For a single paint-only document class change with matching recorded
  inputs, compare the newly built boxes with the existing layout. Keep
  the new pre-layout tree for subsequent edits. Reuse existing positions
  only if the structure, box contents, root font and layout-affecting
  styles agree. Run a normal layout on mismatch.
* Avoid copying HTML-only command buffers for image expansion. Paint
  ordinary inline wrappers in child order when the enclosing context
  already handles positioned descendants. Transparent backgrounds and
  zero-width borders avoid radius calculations.
* A read of the single block body's offset size still flushes pending
  writes. It can use the measured border box without allocating a map
  for the entire page. Other geometry reads still have the complete
  source, including fragment unions.
* Scroll listeners can reuse a matching forced layout or update paint
  after the initial scroll has been applied. A further scroll within
  the task still prevents reuse. The forced layout already measured
  scroll bounds and sticky constraints. Update the shifts for the
  current window position.
* Preserve the observer callback's mutation log. Replacing its dirty
  mark with an untracked layout request made the entire document dirty.
  Unread data and ARIA changes can now keep the display list even on
  elements with simple inline dimensions. Selector and attribute reads
  still invalidate. ARIA edits refresh the accessibility snapshot.
* Repeated forced measurements after a single inline width or height
  change can reuse pre-layout boxes outside the changed block. The
  second qualifying read on a large document can retain the build.
  A splice requires matching environment and DOM generations, one
  dirty root, stable numbering and matching computed properties beyond
  the dimensions. The full layout still runs to place surrounding boxes.

See [frame logging](../FRAME_LOG.md) for the new diagnostics. The
desktop samples routine relayout messages and the presenter reports
a failed presentation once per failure episode.

## Scroll listener results

The control for this experiment is the intermediate build with the
HTML class, body size and inline paint optimizations, before the
listener and observer changes. Both programs ran the same handlers
over the static 31,614-element document. There were two eight-step
runs per build, in control, candidate, candidate, control order.
Each step moves the window by 80 CSS pixels, alternating down and up.

Times are in milliseconds. The first step is the midpoint of two
observations. Steady uses the median after one setup step for color,
two for width and one for the remaining cases. The mean includes
every step. Single observations are measured in whole milliseconds.

| Listener work | First before | First after | Steady before | Steady after | Mean before | Mean after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Change one background color | 284.5 | 318.5 | 257.5 | 34 | 261.9 | 70.2 |
| Set width, read offsetWidth | 542.5 | 309 | 470.5 | 123 | 481.4 | 170.2 |
| Set an unused ARIA label and data attribute | 250 | 4 | 239 | 2 | 240.1 | 2.4 |
| Update data from an intersection observer | 253.5 | 4 | 250 | 2 | 250.6 | 2.6 |

The color listener ran layout once per eight steps, down from eight.
Its first step regressed by 34 ms while preparing the retained
pre-layout tree. The next seven steps still regenerated the display
list. The width listener made eight forced reads in each run. The
second candidate step took 315 ms at the midpoint. Subsequent reads
rebuilt only the measured block before laying the document out again.
Neither metadata case requested a relayout on the candidate. The last
width was 108 px, the last color blue, the observers delivered nine
times including the initial report, and the final scroll offset was
zero on both builds. The two expensive paths still exceed 16.7 ms.

## Final HTML comparison

The control was `261a05d8d`. The parity-capture executable SHA-1
prefixes were `fe3e527f` and `11fee57f`. The static replay used
four runs of each in ABBA BAAB order. The figures below are medians
in milliseconds from the engine's relayout and forced-read logs.
The initial row excludes parsing and process startup.

| Stage | Before | After |
| --- | ---: | ---: |
| Initial relayout | 396.6 | 383.4 |
| First root class change | 221.1 | 164.3 |
| ↳ Build boxes and styles | 98.7 | 98.0 |
| ↳ Layout | 45.5 | 0.0 |
| ↳ Generate display list | 26.8 | 21.2 |
| Append, forced read | 76.6 | 91.5 |
| Append, publish | 56.2 | 45.3 |
| Text, forced read | 79.9 | 80.7 |
| Text, publish | 44.4 | 31.5 |
| Remove, forced read | 73.7 | 74.7 |
| Remove, publish | 54.9 | 43.0 |

The first class change got 26% faster. It still walked 31,616 nodes.
The slower forced read after appending the SVG needs investigation.
The read rebuilt only five elements, but even after that localized
build a full layout remained. The following publish reused that layout.

The quick Census2x test ran only the two 2x HTML pages. The first
control exceeded the runner's CPU load threshold (7.0). The other
three runs passed the load check. All four completed without engine
errors, broken pages or a clock warning. These are raw times in
milliseconds. The run produced no overall score.

| Phase | Control, high load | Candidate 1 | Candidate 2 | Control 2 |
| --- | ---: | ---: | ---: | ---: |
| Loaded HTML, total | 1192.9 | 1114.3 | 1088.7 | 1187.5 |
| Time to load event | 356.55 | 357.6 | 346.5 | 354.55 |
| Class toggle | 239.75 | 181.4 | 176.5 | 237.75 |
| Scroll | 20.3 | 19.85 | 22.3 | 20.9 |
| Scripted HTML, total | 2414.6 | 2233.95 | 2277.9 | 2335.8 |
| Class toggle | 248.85 | 185.5 | 188.6 | 249.0 |
| Scroll | 21.35 | 21.2 | 19.15 | 20.4 |

The class toggle improved consistently on both pages. Time to load
and the suite's scroll phase overlapped. The larger scroll improvements
above apply specifically to pages doing work in listeners. The toggle,
append, text and removal phases all still exceeded budget on both pages.
These runs cannot establish a change in frame loss relative to Chrome.

## Correctness

The scripted replay matched 31,614 elements, 13 action results, five
frame captures, 22,475 display commands (22,852 after expanding the
batches) and both 2x SVG page captures. Across the four crates, 357
focused tests passed and four were ignored. These tests cover
geometry reads, accessibility, CSS attribute dependencies, forced
layout reuse, scroll callbacks, observers, paint order and diagnostics.

## Reproducing the measurements

Use the same Windows host and parity profile for both revisions.
The new example runs each case on a fresh headless view with a
25 px probe block inserted at the start of the static test document.
To run it on a control checkout, copy the example there unchanged.
The timings include dispatch, listener work, observer callbacks, layout
and offscreen rendering in `Engine::scroll_view`. The example checks
the number of callbacks, final attributes, width, color and scroll
position.

```powershell
$env:CARGO_TARGET_DIR = 'target/group-a'
cargo build --locked --profile parity -p parity-capture --bin parity-capture --example scroll_mutations
node tests/stress/census2x/generate.js --out target/c3-pages
python -c "import pathlib,re; p=pathlib.Path('target'); (p/'c3-input.html').write_bytes(re.sub(rb'<script\b[^>]*>.*?</script>',b'',(p/'c3-pages/elements-load-2x.html').read_bytes(),flags=re.S))"
target/group-a/parity/examples/scroll_mutations.exe target/c3-input.html
```

Save the control and candidate capture programs as
`target/c7-quads.exe` and `target/c8-verified.exe`. Point
`STRESS_SUITES` at the directory containing the pinned suite.

```powershell
python docs/diagnostics/2026-12-13/scroll_replay.py target/c3-pages target/c7-quads.exe target/c8-verified.exe
python tools/stress/run.py --suite census2x --engine hiwave-headless --ab target/c7-quads.exe target/c8-verified.exe --rounds 2 --out target/c8-timing --load-wait 120 --quick --only elements-load-2x --only elements-script-2x
```

For the isolated stage timings, run the following once per arm with
a fresh output directory. Compare the `relayout cause=` and
`Forced read builds the tree` lines in order.

```powershell
$env:RUST_LOG = 'rustkit_engine=info'
$exe = 'target/c8-verified.exe'
$out = 'target/replay-candidate-1'
New-Item -ItemType Directory -Path $out
& $exe --html-file target/c3-input.html --actions docs/diagnostics/2026-12-12/elements-2x-actions.json --actions-out-dir $out --dump-display-list "$out/list.json" *> "$out/log"
```
