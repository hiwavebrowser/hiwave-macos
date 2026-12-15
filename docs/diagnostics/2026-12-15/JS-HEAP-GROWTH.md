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

- `multi-inspector-code-load` evaluates the same 1.3 MB minified payload many times (each
  `indirectEval` of a function wrapping it) and keeps nothing on purpose: +1.9 GB across one test is the
  engine holding the compiled code or its source text for each evaluation. It is the first thing to look at.
- `segmentation` and `uglify-js-wtb` are also string- and AST-heavy.
- `ML` ran 477 s after `multi-inspector-code-load` (3.6 GB resident at its start) and `mandreel` ran into the
  600 s job-queue limit; whether that slowness is the memory or the tests is not known.

## Not done

- Chrome comparison (report-only in the row): not measured. It needs the browser's whole process tree summed;
  the reading above is one process.
- Live heap vs resident: needs the engine's own heap count, or a forced collection between tests.
- The single-test run of `multi-inspector-code-load` on its own, to see whether +1.9 GB is the test or what
  the 20 tests before it left.
