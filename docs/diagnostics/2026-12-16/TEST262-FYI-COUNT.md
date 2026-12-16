# test262 counted the test262.fyi way (2026-12-16)

Engine: develop ad8d3e8ab (batch 230). Runner: `crates/rustkit-js/examples/test262.rs`, the binary the gate banks, driven by `scripts/test262.py`'s `run_chunk`. Run on aftermath, 6 jobs.

## Method (test262-fyi/data, branch main: `runner/index.js`, `runner/read.js`, `util.js`)

- **Revision.** fyi clones tc39/test262 HEAD at depth 1 on each run. Its current run is at **e4a5a93** (2026-12-12).
- **Files.** Every `.js` under `test/` except names containing `_FIXTURE`: 53,999 at e4a5a93. All six top-level directories are counted (annexB, built-ins, harness, intl402, language, staging). No directory or feature is excluded from the score; features feed only the site's per-feature views.
- **One result per file.** A file passes only if every run passes:
  - Files without `module`, `onlyStrict`, `noStrict` or `raw` run twice, once as written and once with `"use strict";` prepended.
  - `module` and `raw` files run once as written. `onlyStrict` files run once in strict mode, `noStrict` files once in sloppy mode.
- **Pass test (fyi's).** stdout+stderr is checked as text:
  - **Normal tests:** a non-zero exit, a signal, or the words "error", "exception" or "panic" (any case) means FAIL.
  - **Negative tests:** need an error, and the output must name the expected type.
  - **Async tests:** need `Test262:AsyncTestComplete`.
- **Harness.** `assert.js` and `sta.js` go before every test, plus its `includes`, plus a per-engine `$262` (fyi's Boa runtime sets `agent` and `IsHTMLDDA` to undefined).
- **Timeout.** 10 s per run.

This run uses the same file set and the same per-file rule (`test262_fyi_count.py` here: a file passes only if every mode the runner runs it in passes), with a 10 s timeout. Two deviations remain:
- **Our pass test is semantic.** Our runner checks the completion value and the error type. fyi's text match fails a passing test that happens to print "error".
- **Our `$262` may offer more** than fyi gives Boa (for example `agent`).

## Result

| test262 | dir | HiWave | V8 16.1.168 (fyi 12-15) | Ladybird (fyi 11-10, last non-zero) |
|---|---|---:|---:|---:|
| e4a5a93 | **all** | **51,380 / 53,999 (95.15%)** | 52,705 / 53,999 (97.60%) | (no run at this revision) |
| e4a5a93 | annexB | 1,024 / 1,086 | 1,034 / 1,086 | |
| e4a5a93 | built-ins | 23,251 / 23,909 | 23,393 / 23,909 | |
| e4a5a93 | harness | 117 / 117 | 117 / 117 | |
| e4a5a93 | intl402 | 1,976 / 3,421 | 3,378 / 3,421 | |
| e4a5a93 | language | 23,642 / 23,979 | 23,335 / 23,979 | |
| e4a5a93 | staging | 1,370 / 1,487 | 1,448 / 1,487 | |
| e4fbf57 | **all** | **51,211 / 53,790 (95.21%)** | 52,533 / 53,790 | **52,958 / 53,790 (98.45%)** |

- **Ladybird.** fyi has listed 0 since 11-11. Its last non-zero run is 11-10 at test262 e4fbf57 (LibJS 9202bd5), so HiWave is also counted at e4fbf57 to compare on the same tests. fyi keeps only daily totals in `history.json`, so no per-directory Ladybird row is available.
- **Boa.** For reference, upstream Boa on fyi 12-15 (e4a5a93) is 51,541 / 53,999.

The gap to V8 is intl402 (1,402 files) and, in smaller part, built-ins. In `language` HiWave passes more files than V8 by fyi's count.

## Failing files at e4a5a93 by feature (top 10; a file counts under each of its `features`)

| feature | failing files |
|---|---:|
| Temporal | 215 |
| Intl.Locale | 206 |
| explicit-resource-management | 141 |
| TypedArray | 139 |
| Atomics | 128 |
| SharedArrayBuffer | 119 |
| Intl.DurationFormat | 110 |
| import-defer | 100 |
| Intl.NumberFormat-v3 | 99 |
| await-dictionary | 87 |

Failing files with no `features` line mostly sit in intl402 (DateTimeFormat 91, NumberFormat 86, Collator 56) and staging/sm (81).

## A hang the gate does not see yet

`test/language/statements/continue/labeled-continue-label-set-nested.js` and `labeled-continue-label-set.js` (both added to test262 on 2026-12-08, after the gate's pin 2e58f87) send the engine into a loop that the runner's 10 s timeout does not stop. Each runner process was killed by hand after 10+ minutes, and both files count as failing above. When the pin moves past 12-08, the gate's test262 stage would wait for a 300-test chunk's whole deadline (about 3.3 h) on each. Needs a fix (label-set `continue`) and a runner timeout that interrupts this loop.

Re-run: check out tc39/test262 at the revision, then
`python3 docs/diagnostics/2026-12-16/test262_fyi_count.py <hiwave-macos checkout> <test262 runner binary> <test262 checkout> out.json 6`.
