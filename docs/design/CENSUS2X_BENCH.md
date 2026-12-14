# CENSUS2X: our own benchmark, pages twice as heavy as the web's heaviest (design, 2026-12-03)

Census2x is a benchmark we build ourselves. Each page takes one thing real sites do (inline SVG,
elements, depth, text, CSS rules, and so on) and scales it to 2x the heaviest site in our 95-site
census. HiWave, Chrome for Testing 148.0.7778.216 and Ladybird run the same pages the same way.

Four principles govern everything below:

- **Same rules in every browser.** The page times itself, Speedometer-style. HiWave's engine hooks
  never enter the score.
- **Every result says where it broke.** It names the phase, the item and the reason. For a hang or
  crash, it names the phase the page was in.
- **No time without a passing check.** A browser that skips work gets a break, not a fast number.
- **Debug is built in.** Load times and break points are readable from the page panel, the console
  and the record, without a profiler.

This document is the design. The generator, runtime and harness land as separate PRs, in the order
given at the end.

## The panel

Every page ends by drawing a panel: what ran, how long each phase took, what was checked, and what
broke. The layout and wording look like this:

```
census2x / svg-inline · load mode · 2x · n = 1,550          HiWave develop <sha> · 1280×800 @2x
OVER BUDGET: mutate / append 1 svg took <t> ms (budget 100)
Total cold <t> ms · <r>x Chrome · slowest phase: <phase>, <p>%

Phase     Cold   Warm   Spread  Chrome  Ratio  1x→2x  HiWave counter
parse     <ms>   <ms>   ±<p>%   <ms>    <r>x   <g>    —
style     <ms>   <ms>   ±<p>%   <ms>    <r>x   <g>    svg prepass <count>
layout    <ms>   <ms>   ±<p>%   <ms>    <r>x   <g>    boxes <count>
frame     <ms>   <ms>   ±<p>%   <ms>    <r>x   <g>    dl items <count>
mutate    <ms>   <ms>   ±<p>%   <ms>    <r>x   <g>    restyled <count>
scroll    <ms>   <ms>   ±<p>%   <ms>    <r>x   <g>    —
teardown  <ms>   <ms>   ±<p>%   <ms>    <r>x   <g>    —

✓ 1,550 svg in DOM · ✓ sentinel #<i> at (<x>, <y>) · ✓ fill = <colour>
✗ mutate / append: <count> svg re-styled for 1 added (expected ≤ <k>)
Timer <µs> · Clock check <p>% ✓ · Missing: none
Links: 0.5x · 1x · 2x · 4x · pause before phase · copy JSON
```

The panel shows layout and wording only. Its placeholders (`<ms>`, `<r>`, `<count>`) are filled
by a run; this document states no measurement.

The panel is drawn only after the last phase, so it never runs inside a timed span. The same content
goes to the console as `C2X` lines and to the harness as JSON. The page takes these query parameters:

- `?n=` sets an explicit item count.
- `?scale=` sets a multiple of the census maximum (0.5, 1, 2, 4).
- `?only=` runs one phase or a list of phases.
- `?pause=` stops before a named phase, so a debugger or profiler can attach.

## The pages

There are twelve single-measure pages, each moving one measure, so they show which load breaks us.
Three twin pages and one worst-day page check that the findings hold on realistic mixes.

The targets come from the real-site census: the sweep of 2026-11-10 at engine `bd10a85d`, 95 sites.
The maxima still marked pending are being pulled from the same census archive. Until then, those
pages carry a placeholder, and the targets file and every record say so.

| Page | What scales | Heaviest site | 2x target | Stresses in HiWave |
|---|---|---|---|---|
| `svg-inline` | inline `<svg>` icons, 1–3 paths each, styled by class and by attribute | 775 (costco) | 1,550 | SVG paint prepass, cascade |
| `svg-use` | `<use>` references into a sprite of symbols | 256 (ford) | 512 | `use` shadow trees, prepass |
| `elements` | mixed tree with a real tag and class mix | 15,807 (googletranslate) | 31,614 | node table, box build, display list |
| `depth` | nesting depth | pending | 2x | recursion, stack budget |
| `fanout` | children of one node | pending | 2x | sibling walks, flex lines |
| `text` | characters of text: Latin, CJK and emoji | pending | 2x | shaping, font fallback, line breaking |
| `css-rules` | stylesheet rules with a real selector mix | pending | 2x | selector matching, cascade |
| `flex-grid` | nested flex and grid containers | pending (NewsSite shape) | 2x | flex and grid layout, forced relayout |
| `layers` | elements with `transform`, `opacity` and `will-change` | presence only: 87/94, 58/94 and 41/94 sites; counts pending | 2x | layers, paint |
| `animate` | elements animating at once, 2 s of frames | presence only: 65/67 sites animate; counts pending | 2x | animation tick, paint per frame |
| `shadow` | custom elements with shadow roots and slots | presence only: 6/20 top sites; counts pending | 2x | shadow cascade, slotting |
| `images` | `data:` URI images of mixed sizes | pending | 2x | decode, image layout |

### Twin pages

These are statistical twins of the three heaviest real pages: costco, nytimes and googletranslate.
Each keeps its page's tag mix, depth and class distributions, and its SVG and text volume, scaled 2x.
Only counts leave the census archive. No site content is copied. The twins check that a gain on a
single-measure page holds on a realistic mix.

### Worst day

This page puts every measure at its 2x target at once. No real site looks like this, and the report
says so. It is the ceiling test: it must load without a hang or crash, at whatever speed.

### Content that can't be cached away

The content comes from a seeded generator, with three properties:

- a few hundred class names in a Zipf mix;
- varied icon paths;
- real tag proportions.

So no engine can share one computed style across 31,000 identical nodes and look fast. The same seed
always gives the same bytes, and a test checks that.

## One run of one page

Each page runs in two modes:

- **Load mode.** The content is in the HTML file, as on a server-rendered site. An inline script at
  the top of the page marks the start. Further inline marks record the end of parsing,
  `DOMContentLoaded`, `load` and the first frame. HiWave has no navigation-timing API
  (`PerformanceNavigationTiming` is absent), so every browser uses these inline marks.
- **Script mode.** The page builds the same content from JavaScript, as a framework would.

Both modes then run the same later phases. Each phase is timed with `performance.now()`, and nothing
else runs inside a timed span.

| Phase | What the page does | What it stresses |
|---|---|---|
| gen (script mode) | JavaScript builds the node list from the seed | the JS engine: where the JIT work and this benchmark overlap |
| build (script mode) | `createElement` and `setAttribute` into a fragment | calls from JS into the DOM |
| parse / attach | load mode: the parser reads the file; script mode: the fragment is appended | HTML parser, DOM insertion |
| style | reads `getComputedStyle` on the last element | cascade, SVG paint prepass |
| layout | reads `body.offsetHeight` and the last element's `getBoundingClientRect` | box build, flex and grid, text shaping |
| frame | waits for a rAF callback, then a `MessageChannel` message | paint, display list, raster |
| mutate ×4 | toggles a class on the root; appends 1 svg; edits 100 texts; removes 1 subtree. Each is followed by layout and a frame | invalidation: the ideal cost does not grow with the page |
| scroll | 10 steps to the bottom, one frame each | paint and raster while scrolling |
| teardown | removes the content, then waits one frame | DOM removal; RSS is sampled after |

The frame phase uses Speedometer 3's method, a rAF callback followed by a `MessageChannel` message,
so its results read the same way as Speedometer's.

Style and layout are split by forced reads. That split is approximate and works differently in each
engine. Their sum is reliable.

## How a break is caught and named

"Where it breaks" covers more than a slow phase. A page can't report its own hang or crash, so for
those the harness reads where the page stopped from the last progress message it sent.

| Break | How it's caught | What the result says |
|---|---|---|
| Script error | `try`/`catch` around each phase, plus `window.onerror` | **ERROR** in the phase, with message and stack |
| Missing feature | feature detection when the page starts | **SKIP** for that phase, naming the feature; never a crash |
| Wrong result | checks after each phase, outside the timing: element count; sentinel boxes at positions worked out in advance; computed-style probes; SVG sizes | **BREAK** with expected and actual, e.g. "item 4,812: expected x=640, got 0" |
| Cut work | a phase that started and never ended, or counts that come up short (e.g. HiWave's script budget stopped it) | **BREAK**, with no time recorded |
| Hang | the harness watchdog fires; the last progress message names the phase | **HANG** in the phase, at size n |
| Crash | the browser process exits mid-run | **CRASH** after the last phase reported |
| Too slow | a phase goes over its budget | **OVER BUDGET**: the time is still recorded, and flagged |
| Draws wrong | full mode compares a screenshot with Chrome's | pixel diff % (report only) |

The harness prints each phase as it starts, so a hang shows its phase on the terminal at once.

When a page breaks at some size, the harness retries at half the size until it passes. The result
records both the last size that passed and the first size that broke.

## Rules that keep the numbers honest

- **No time without a passing check.** A browser that dropped elements, didn't render `<use>`, or was
  cut short by a budget gets a BREAK, never a fast number.
- **Clock check.** The page's own total time is compared with the harness's wall clock. If they differ
  by more than 5%, the run is void and marked **CLOCK SUSPECT**. This catches two failures: the
  probe-artifact "fast clock" from November, and a run that used the capture tool's pinned clock by
  mistake.
- **Nothing extra inside a timed span.** Progress messages, checks, counter snapshots and the panel all
  run between phases. The panel is drawn only after the last phase.
- **Cold apart from warm.** The first iteration is reported on its own, because it is what a user
  feels. The warm number is the median of the other iterations, shown with its spread. A spread over
  10% is marked **NOISY**.
- **Same conditions for every browser.** Headed, 1280×800 at 2x, fonts named explicitly, no network,
  a fixed seed. Every record carries the build or commit id of every browser.
- **Pinned comparators.** Chrome for Testing 148.0.7778.216, and Ladybird built from source on
  Aftermath at a pinned commit. A base-vs-base control pair runs in full mode.

The clock check and the rule of no time without a passing check are part of v1. They are not
follow-ups.

## The score

One number per HiWave run, higher is better:

    score = 100 × geomean over the 2x pages of (Chrome ms ÷ HiWave ms)

The times are each page's total. 100 means parity with Chrome, above 100 is faster than Chrome, and
below 100 is slower.

A broken page (ERROR, BREAK, HANG, CRASH, CLOCK SUSPECT) has no time, so it is left out of the mean.
The result then lists it by name next to the score. A score is never shown without its list of
broken pages.

The score appears in the result JSON and in the panel's verdict line. It is a score, not a block: it
is reported many times a day, and it gates nothing. The P5 counter gate is the gate.

## Three numbers per page, per browser

### Speed: ratio to Chrome

This is HiWave's time divided by Chrome's, per phase and in total, with Ladybird alongside. The
headline is the geometric mean of the total ratio over the single-measure pages at 2x. Once we beat
Chrome, it drops below 1.0.

### Scaling: growth from 1x to 2x

This is the time at 2x divided by the time at 1x. A value of 2.0 means the cost grows in line with
the page. Anything above 2.2 is flagged as superlinear. Growth is where real sites hang, so this
number points at the code to fix. The 4x points confirm it.

### Breaking point: capacity

Ramp mode doubles the page until a budget fails, then narrows in, MotionMark-style. It reports the
largest page each browser handles, as a multiple of the heaviest real site.

The wording takes this form (a template, not a result): "HiWave holds `<k>`x of costco's SVG
count within budget; Chrome holds `<m>`x".

The starting budgets are:

- load ≤ 2 s;
- each small change ≤ 100 ms;
- scroll frames ≤ 16.7 ms.

## Deep debug, beyond the score

### HiWave: counters per phase

With `HIWAVE_BENCH_HOOKS=1`, the page snapshots the work counters (the #1621 stack) between phases,
outside the timed spans:

- elements restyled;
- SVG prepass recomputes;
- boxes built;
- shape-memo misses;
- display-list items.

The panel shows the top counter for each phase. A line of the form "`<count>` svg re-styled for 1
added" names the bug.

The hook contract is `window.__hiwaveBench = { snapshot(): object }`, present only when the
environment variable is set and called only between phases. Other browsers don't have the hook, so it
does nothing there. The counters seat owns the engine side; the page side calls `snapshot()` and
stores the deltas next to the times, never in them.

### HiWave: phases in the flight recorder

The page's `performance.mark` and `performance.measure` calls go into the flight recorder log, so
engine events line up under the page's phase names. HiWave supports both calls. The per-frame stage
split from FRAME-STAGES covers the frame phases.

### Chrome: its own breakdown

Full mode records a Chrome trace of the same page. Its ParseHTML, UpdateLayoutTree, Layout, Paint and
Commit events map to our phases, which gives a per-subsystem gap table of HiWave against Chrome. Until
now we had no per-function Chrome profile, so gap shares were known only to an order of magnitude.

### Visual check

Full mode takes a screenshot of each page after layout and compares it with Chrome's, using the
board's pixel diff. A diff means the page drew differently, even if every check passed. Iris triages
those diffs, and Reduce turns each break into a minimal repro.

### Report viewer

`report.html`, opened in Chrome, shows:

- a scoreboard of pages × browsers;
- the phase waterfalls side by side;
- a log-log curve of time against size for each browser;
- the breaks list;
- HiWave's subsystem bars next to Chrome's trace categories.

The noon digest carries the scoreboard.

### The per-batch gate

At 1x, the pages are fixed inputs for the P5 counter gate. A PR that makes "append 1 svg" re-style
1,550 elements fails in the batch, before any night run sees it.

## Where it runs

Census2x is a standard Aftermath test, run and reported many times a day. Anyone can also run
`--quick` at any time. It takes about 60 s per browser, but its numbers are only
indicative. Receipts come from `--full` and `--ramp` on Aftermath, inside the 18:00–09:00 night
window, never beside a build.

Census2x plugs into `tools/stress/run.py` as a fourth suite. It reuses that tool's pieces rather than
a second protocol:

- the loopback server;
- the progress, error and result endpoints;
- the plain-GET fallback for engines whose POST is broken;
- the `last_progress` record of where a run stopped.

The in-page runtime is written in old-style script, like `tools/stress/reporter.js`, because it has
to run in an engine that fails the benchmark.

| Mode | Pages | Iterations | Where |
|---|---|---|---|
| `--quick` | every single-measure page and the worst-day page, at 1x and 2x | 3, medians | anywhere; indicative |
| `--full` | adds 0.5x and 4x, the twins, the Chrome trace, the screenshot diff and the base-vs-base control | 10 | Aftermath, night window |
| `--ramp` | doubles each page until a budget fails, then narrows in | until the break point | Aftermath, night window |
| `--ab BASE HEAD` | the quick pages, two HiWave binaries interleaved in the same window | 3 per binary | anywhere; the implementer's fast loop |

`--ab BASE HEAD` reports a delta per page and phase, plus the score delta. Because the two binaries
run interleaved in one window, the machine's drift falls on both.

`--chrome-ref <file>` reuses cached Chrome and Ladybird times when the file's page-set sha matches
the pages being run. A quick run then runs only HiWave. A sha that does not match is refused, never
silently reused.

### The result JSON

A relay script must be able to diff two results without reading the detail, so the record leads with
a flat summary block:

- the score, and the broken pages by name;
- each page's total (median), keyed by page name;
- the browser build ids, machine, mode and page-set sha.

The detail follows: every phase, every iteration, every check, the counters, and the last progress
message. The gate agent's Aftermath job and relay read this record, so the `run.py` census2x
options (`--quick`, `--full`, `--ramp`, `--ab`, `--chrome-ref`) and the summary block's keys stay
stable once they land.

Generated pages are not committed. The generator writes them to an ignored output directory from the
targets JSON. That file carries the census maxima, the factor, the seed and the census receipt. A
re-census regenerates the pages; nobody edits a page by hand.

## Guards against fooling ourselves

- A fix that speeds up only a single-measure page, and no twin page or board site, doesn't count as a
  win.
- Every perf PR from this work names the Census2x page, the phase and the counter it moves. This
  extends the existing rule that a perf PR needs a profile, an expected counter move and a named site.
- Our own benchmark is easy to overfit. The real-site board and Speedometer, MotionMark and JetStream
  stay in the weekly report.
- Ladybird and Chrome numbers stay internal until the project lead decides to publish. Public text
  states only measured reference numbers.

## Order of work and owners

Listed in dependency order. Each implementer works in their own checkout, one row at a time.

1. **Inputs.** Census pulls the pending maxima from the archive: depth, fanout, text, CSS rules, layer,
   animation, shadow and image counts. It also pulls the shape profiles of the three twin pages. This
   is read-only, and only counts leave the archive. *Census.*
2. **Core.** First this design as a docs-only PR. Then:
   - the generator and the targets JSON;
   - the in-page runtime: phases, checks, progress messages, clock check, panel and console lines;
   - `svg-inline`, `svg-use` and `elements`, in both modes;
   - the census2x suite in `run.py`, with `--quick` on HiWave and Chrome.

   *Overlap seat.*
3. **Debug depth.**
   - HiWave hooks for per-phase counters and page marks in the flight recorder, then the 1x pages in
     the P5 counter gate. *Counters seat.*
   - Chrome traces and the screenshot diff in `run.py`. *Mac seat.*
   - Ladybird built at a pinned commit on Aftermath, as a daytime build job. *Mac seat.*
4. **Breadth.** The other nine single-measure pages, the twins, worst day, `--ramp` capacity and
   `report.html`. *Overlap seat.* Reduce makes a minimal repro of each break, and Iris triages the
   pixel diffs.
5. **Fixes.** Ranked by the capacity gap and the growth figure. Already visible:
   - the SVG prepass recompute: #1627, then skipping work when nothing it depends on changed;
   - small changes whose cost grows with the page;
   - the box-tree rebuild (#1490);
   - the shape memo (#1598);
   - JS-to-DOM call cost in the build phase (the call-path work, JIT S0).

   *Implementer seats; reviewer seats review.*

## Open decisions for the project lead

- **The week's focus.** The proposal: Census2x and the fixes it finds lead the week. JIT rows already
  in flight finish. New JIT rows come from the benchmark's gen and build phases, where the JIT work
  and stress overlap.
- **Budgets for capacity.** Load ≤ 2 s, each small change ≤ 100 ms, scroll frames ≤ 16.7 ms. These are
  starting points.
- **Name.** "Census2x" is a working name, to be revisited if the benchmark is ever published.

## Sources

- The real-site census and Trace's findings, 2026-12-03.
- `tools/stress/README.md` at develop `4a9765ef`.
- HiWave's web-API census probe: `performance.mark`/`measure` are supported;
  `PerformanceNavigationTiming` is absent.
