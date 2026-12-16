# JS-HEAP-GROWTH: which JetStream tests hold on to memory

The 12-15 nightly's JetStream arm was ended by `parity-capture`'s own memory cap at 6144 MB (JETSTREAM-EXIT,
#1919). This is the first look at where the memory goes. **Resident set size is not the live JS heap**: it
includes garbage not yet collected and memory the allocator keeps after a free, so a number here is an upper
bound on what a test retained, not a leak count.

## Instrument

`tools/stress/run.py` reads the engine process's resident MB at every progress event (`ps -o rss=`), and the
record has `rss_by_test`: per test, the resident MB when it started and `grew_mb`, the next test's start
minus its own. That is growth over the test, including what it left behind; it is not the test's peak.
Real-window and headless HiWave runs only (Chrome is several processes; not read).

## Run

Linux lane box (12 cores, 60 GB), develop fa798a8a8 `parity-capture` release, the nightly's flags
(`HIWAVE_STRESS_TURN_BUDGET_MS=600000 ... --suite jetstream --skip WSL --skip float-mm.c --env HIWAVE_NESTED_CONTEXTS=1`),
cap raised to 40000 MB. 24 tests ran in 3237 s and the run ended `hung`: `mandreel` hit "Job queue execution timeout
(600s)" (a different end from the nightly's, which was the memory cap). The table is every test with a reading;
`rss_by_test` is in the run record.

| test | started at | resident at start | grew over the test |
|---|---|---|---|
| multi-inspector-code-load | 2073 s | 1745 MB | **+1880 MB** |
| segmentation | 574 s | 1000 MB | +720 MB |
| uglify-js-wtb | 67 s | 593 MB | +245 MB |
| splay | 508 s | 861 MB | +139 MB |
| octane-zlib | 1528 s | 1692 MB | +128 MB |
| prepack-wtb | 1158 s | 1618 MB | +74 MB |
| (the other 17) | | | -104 .. +39 MB |

Two tests shrank (`regexp` -104 MB, `octane-code-load` -76 MB), so the engine does give memory back; the
run mostly climbs. Summed, the positive growth is 3250 MB, 58% of it in `multi-inspector-code-load`.

## Reading

- `multi-inspector-code-load` evaluates the same 1.3 MB minified payload many times (each `indirectEval` of
  a function wrapping it) and keeps nothing on purpose. Hypothesis, not shown: the engine holds the parsed or
  compiled form (or the source text) of each evaluated script for a while after the script is dropped. It
  is the first thing to look at (EVAL-FOOTPRINT).
- `segmentation` and `uglify-js-wtb` are also string- and AST-heavy.
- `ML` ran 477 s after `multi-inspector-code-load` (3.6 GB resident at its start) and `mandreel` ran into the
  600 s job-queue limit; whether that slowness is the memory or the tests is not known.

## Not done

- Chrome comparison (report-only in the row): not measured. It needs the browser's whole process tree summed;
  the reading above is one process.
- Live heap vs resident: needs the engine's own heap count, or a forced collection between tests.
- (Done, below: the single-test run.)

## `multi-inspector-code-load` on its own

`--only multi-inspector-code-load`, same binary and flags, the engine's resident MB sampled every 5 s
(scored 6.36, 91 s):

| seconds | 0 | 5 | 10 | 15 | 20 | 31 | 41 to 81 |
|---|---|---|---|---|---|---|---|
| resident MB | 399 | 958 | 1461 | 1965 | 2408 | 2584 | 2613 to 2618 |

It climbs about 100 MB a second for the first ~25 s, then **stays flat at about 2.6 GB** for the rest of the
test. So the +2.2 GB is the test's own (it matches the +1.88 GB it added inside the suite, where it started from
a higher base), and it is a ceiling, not a leak: later iterations reuse the memory, so the engine does collect,
but only after about 2 GB has built up. Roughly 100 MB of engine memory per evaluation of a 1.3 MB payload.
The nightly's 6 GB is plateaus like this stacking, since resident memory is not returned to the OS between
tests. Two possible levers, both engine work: the per-evaluation footprint, and collecting earlier.
