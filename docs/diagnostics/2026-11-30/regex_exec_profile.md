# REGEX-EXEC: where `RegExp.prototype.exec` spends its time (2026-11-30)

Machine: the gate Mac (Apple Silicon), no gate running. Harness: `crates/rustkit-js/examples/jsbench.rs`
with #1530's script-thread change applied locally, release profile with
`CARGO_PROFILE_RELEASE_STRIP=false`. V8: node 25.8.1 `--jitless`
(`docs/diagnostics/2026-11-15/jsbench.mjs`). Base: develop `ab7ccb91`.

## Before: `sample` of 1M `R.exec(S)` (`/([a-z]+)-(\d+)/` on `"xx foo-123 yy"`)

Inclusive share of the script thread's samples:

| | share |
|---|---|
| `RegExp::abstract_builtin_exec` | 82% |
| `create_data_property_or_throw` (index, input, groups, each element; the unused indices list) | 38% |
| `Array::array_create` (A and the indices list, every call) | 17.5% |
| `boa_gc::Collector::collect` (allocation-driven) | 15% |
| the matcher (`regress` `next_match_with_prefix_search`) | 10% |

## The change

The result array comes from a cached shape (`index`, `input`, `groups`, and `indices` with `d`)
with its elements as dense storage, in one step; the indices list and the match's index pair are
made only with `d` (`third_party/boa_engine/PATCHES.md`, `regex-exec-result`).

## After

| micro (ms per run) | develop | this change | V8 `--jitless` |
|---|---|---|---|
| 1M `exec`, two captures | 1,740 | 700 | 237 |
| 500k x 3 `exec` with `g` and a named group (a `while (m = R.exec(S))` loop) | 2,940 | 1,500 | 310 |
| 1M `test` (`test` builds the exec result too) | 1,450 | 652 | 374 |
| 20k x (`match(/\d+/g)`, `replace(/(..)(..)/g, "$2$1")`, `split(/\d+/)`) on 300 chars | 9,600 | 5,490 | 365 |

(Two interleaved runs of each arm, 4 iterations each; the numbers are their steady values.)

`sample` of the exec micro after the change: the matcher is now ~21% of the thread, the result's
creation ~18% (most of it the garbage collector, which the allocation triggers), and regress's
backtrack stack growing from empty on every match ~10% (`RawVec::grow_one` under `try_at_pos`:
regress makes a new `MatchAttempter`, with an empty `Vec`, per search).

## What is left (rows)

- **REGEX-BTS**: regress allocates and grows its backtrack stack on every search; reserving it
  (or keeping one per regex) is ~10% of `exec`. That code is regress, which #1537 vendors; do it
  after #1537 lands.
- **REGEX-PROTO-FAST**: `String.prototype.match`/`replace`/`split` are still 15x V8's interpreter.
  They run the spec's generic `RegExp.prototype[@@match/@@replace/@@split]`: each call `Get`s
  `flags` (a getter that reads eight flag getters), `exec`, `lastIndex` through the ordinary
  property path, and `split` constructs a new RegExp (a pattern compile) per call through
  `SpeciesConstructor`. V8 takes a fast path when the regex and `RegExp.prototype` are unmodified;
  that check plus direct calls into `RegExpBuiltinExec` is the next step.
