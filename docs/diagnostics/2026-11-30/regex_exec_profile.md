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

## JetStream workloads (rule 4)

`docs/diagnostics/2026-11-15/run_tiers.py --engines rustkit`, base = origin/batch/151 `3e8394cf` (develop
once #1545 lands; it has #1537), this change rebased onto it; release jsbench, both from one target
directory; arms interleaved x3, 6 iterations each, steady = median of iterations 2-6; each cell is the
median of the three rounds, then the rounds.

| workload | batch 151 (ms, 3 rounds) | this PR (ms, 3 rounds) | change |
|---|---|---|---|
| richards | 670.6 (675, 671, 663) | 661.2 (675, 660, 661) | -1.4% |
| delta-blue | 526.6 (527, 512, 527) | 515.5 (528, 515, 512) | -2.1% |
| raytrace | 712.4 (715, 698, 712) | 700.5 (720, 696, 700) | -1.7% |
| navier-stokes | 185.5 (189, 186, 185) | 184.0 (189, 181, 184) | -0.8% |
| crypto | 383.1 (391, 379, 383) | 382.2 (384, 382, 381) | -0.2% |
| splay | 333.2 (340, 320, 333) | 323.7 (326, 324, 319) | -2.9% |
| earley-boyer | 573.2 (582, 573, 566) | 563.5 (564, 555, 566) | -1.7% |
| Babylon | 248.2 (254, 246, 248) | 246.8 (247, 242, 247) | -0.6% |
| Air | 220.7 (223, 220, 221) | 214.4 (221, 210, 214) | -2.8% |
| Basic | 182.2 (182, 176, 185) | 175.8 (177, 173, 176) | -3.5% |
| cdjs | 1043.1 (1076, 1027, 1043) | 1049.5 (1063, 1049, 1030) | +0.6% |
| hash-map | 1040.9 (1051, 1041, 1030) | 1024.3 (1029, 1024, 1019) | -1.6% |
| UniPoker | 272.9 (279, 267, 273) | 264.2 (264, 264, 264) | -3.2% |
| ai-astar | 427.3 (431, 415, 427) | 424.1 (432, 424, 415) | -0.8% |
| stanford-crypto-sha256 | 285.4 (292, 280, 285) | 285.2 (288, 285, 282) | -0.1% |
| OfflineAssembler | 1354.9 (1415, 1355, 1329) | 1227.9 (1228, 1270, 1222) | -9.4% |

geomean over 16 workloads: develop 435.4 ms, this PR 426.6 ms (-2.0%)
without OfflineAssembler (15): -1.5%

OfflineAssembler (-9.4%), Basic (-3.5%) and UniPoker (-3.2%) run regexes in their hot paths. The
workloads that do not (richards, delta-blue, splay, ...) also read 1-3% lower; this change does not touch
their code, so treat that part as run-to-run or build-layout noise, not as a gain. Micros in the same
session (steady ms, two interleaved runs): 1M `exec` 1,737 / 1,720 -> 705 / 677; the `g` loop 2,911 /
2,869 -> 1,463 / 1,484; 1M `test` 1,456 / 1,463 -> 631 / 630; the match/replace/split mix 9,601 /
9,562 -> 5,269 / 5,266.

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
