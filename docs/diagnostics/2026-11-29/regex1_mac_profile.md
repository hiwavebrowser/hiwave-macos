# REGEX1 and the Mac profile the JIT plan asked for (2026-11-29)

Machine: the gate Mac (Apple Silicon, macOS 26.5), no gate running, load ~2.5. Harness:
`crates/rustkit-js/examples/jsbench.rs` with #1530's script-thread change applied locally (not
part of this PR), release profile with `CARGO_PROFILE_RELEASE_STRIP=false` for symbols. V8 is
node 25.8.1 `--jitless` through `docs/diagnostics/2026-11-15/jsbench.mjs`. JetStream 2.2 at the
pin in `tools/stress/pins.json`.

## REGEX1: where OfflineAssembler's time went

The JIT plan (`docs/diagnostics/2026-11-15/jit_plan.md`) named regex literal compilation as the
likely cause of OfflineAssembler's ~430x against V8's interpreter. #1192 (`regex-literal-cache`,
landed 2026-11-15) already compiles a literal once per code block, and on develop `a66724264`
OfflineAssembler was still **34.9 s per iteration** (V8 `--jitless`: 82 ms, 427x). A literal now
costs ~0.12 us per evaluation (1M evaluations of `/ab+c/g` in a loop: 122 ms; V8 `--jitless`
15 ms), so compiling was no longer the cost.

`sample` (10 s) on OfflineAssembler: **~95% of samples in regress's backtracker**
(`MatchAttempter::try_at_pos` 6,563, `next_match_with_prefix_search` 654, of ~7,350 running
samples). The lexer (`RexBench/OfflineAssembler/parser.js`, `lex`) matches `^`-anchored literals
(`/^#([^\n]*)/`, `/^\n/`, `/^[a-zA-Z]([a-zA-Z0-9_.]*)/`, ...) against the whole rest of the
source string, one after another until one matches. regress has a start-anchored shortcut (try
position 0 only) but skips it when built with its `utf16` feature, which Boa enables, so each
failing `^` match tried every position of the remaining source. Micro: 1,000 failing
`S.match(/^#([^\n]*)/)` on a 100k-character string, **324 ms** here vs **0.08 ms** in V8
`--jitless`.

Sticky (`y`) regexes had the same shape: Boa emulated sticky by searching from `lastIndex` and
rejecting a later match, so a failing sticky match was linear in the rest of the string and
`split` (sticky splitter at every position) was quadratic.

Fix (this PR): regress vendored in `third_party/regress`, the anchored shortcut enabled under
`utf16` (`regex-anchored`) and a one-position `find_at_*` used for sticky exec (`regex-sticky`).

| measure | develop | this PR | V8 `--jitless` |
|---|---|---|---|
| OfflineAssembler, ms per iteration (steady) | 34,900 | 1,335 | 82 |
| 1,000 failing `^` matches, 100k chars | 324 ms | 1.7 ms | 0.08 ms |
| 1M evaluations of a literal | 122 ms | 119 ms | 15 ms |
| 1M `exec` of a fixed literal (`/([a-z]+)-(\d+)/`) | 1,740 ms | 1,735 ms | 239 ms |
| 1M `test` of a fixed literal | 1,416 ms | 1,419 ms | 372 ms |

`exec` (7.2x V8's interpreter) is not the regex engine: in a `sample` of the exec micro the
matcher is ~5% of running samples; the rest is building the result array (generic
`define_own_property` per element and for `index`/`input`/`groups`, property-map inserts,
hash lookups) and `lastIndex` reads/writes through the generic property path. That is a
result-object template (V8 builds the match array from a fixed map), not a cheap patch; left as a
row (REGEX-EXEC).

### All 16 workloads, develop vs this PR

`docs/diagnostics/2026-11-15/run_tiers.py --engines rustkit` (6 iterations, steady = median of 2..6),
arms interleaved (develop, PR) x3; each cell is the median of the three rounds' steady values,
then the three values (file order, not chronological).

| workload | develop (ms, 3 rounds) | this PR (ms, 3 rounds) | change |
|---|---|---|---|
| richards | 761.6 (753, 762, 762) | 753.1 (763, 753, 748) | -1.1% |
| delta-blue | 579.0 (579, 580, 579) | 585.3 (585, 569, 591) | +1.1% |
| raytrace | 740.6 (740, 741, 744) | 738.3 (761, 734, 738) | -0.3% |
| navier-stokes | 188.7 (189, 187, 190) | 184.3 (185, 183, 184) | -2.3% |
| crypto | 389.6 (390, 389, 399) | 388.4 (397, 388, 388) | -0.3% |
| splay | 330.8 (331, 332, 325) | 327.4 (344, 327, 327) | -1.0% |
| earley-boyer | 577.1 (576, 577, 577) | 574.0 (579, 572, 574) | -0.5% |
| Babylon | 258.6 (260, 259, 257) | 266.8 (267, 260, 279) | +3.2% |
| Air | 214.7 (215, 218, 213) | 211.7 (220, 211, 212) | -1.4% |
| Basic | 193.4 (193, 195, 193) | 189.6 (201, 190, 189) | -2.0% |
| cdjs | 1132.5 (1171, 1132, 1132) | 1119.2 (1161, 1116, 1119) | -1.2% |
| hash-map | 1123.6 (1124, 1126, 1120) | 1106.7 (1134, 1102, 1107) | -1.5% |
| UniPoker | 278.7 (279, 280, 277) | 276.2 (285, 275, 276) | -0.9% |
| ai-astar | 458.2 (458, 459, 457) | 449.2 (466, 449, 449) | -2.0% |
| stanford-crypto-sha256 | 284.2 (284, 284, 284) | 281.1 (1222, 280, 281) | -1.1% |
| OfflineAssembler | 34789.8 (34790, 34507, 35429) | 1336.4 (1484, 1336, 1331) | -96.2% |

geomean over 16 workloads: develop 554.1 ms, this PR 448.8 ms (-19.0%)
without OfflineAssembler (15): -0.8%

Babylon's +3.2% is one slow round (279 ms); a recheck (15 iterations, interleaved x3) gave
develop 270.7 / 271.3 / 270.1 ms and this PR 268.6 / 270.7 / 269.2 ms, no difference. One
stanford-crypto-sha256 round of the PR arm read 1,222 ms (a disturbance; the other two are 280
and 281). earley-boyer and Basic, which failed in the 2026-11-15 table, both run here (the harness
ran on a script thread, #1530's change, and the legacy RegExp statics have landed).

## The Mac profile (richards, Babylon, hash-map)

`sample` for 10 s on each, this PR's build (none of the three uses regexes in its hot path).
Self time, thread waits excluded, grouped by function name (a rough grouping):

| bucket | richards | hash-map | Babylon |
|---|---|---|---|
| value drop (`drop_in_place<NanBoxedValue>`, refcount decrement) | 16.4% | 15.7% | 12.5% |
| thread-local lookups (`_tlv_get_addr`) | 6.0% | 5.0% | 5.1% |
| property reads (get_by_name, inline cache, ordinary_get*, property map, key compare, hash lookups) | ~30% | ~21% | ~29% |
| calls and frames (call, push_frame, return, `this`, push/pop register, arguments) | ~18% | ~17% | ~14% |
| dispatch loop (`Context::run` self) | 5.2% | 5.8% | 4.0% |
| property writes | 4.0% | 3.5% | 4.3% |
| malloc/free | 1.1% | 1.4% | 5.6% |

What this adds to the JIT plan's split (which came from counters and micro-loops on Linux):

- **It agrees that dispatch is small** (4-6% self time in the run loop), so a baseline JIT (S1)
  is bounded as the plan says.
- **Refcount traffic is the largest single item on the Mac**: dropping a value is 12-16% of
  samples, and on macOS every thread-local access is a call (`_tlv_get_addr`, 5-6%; on richards
  ~40% of those come from the value drop). S0 item 4 (value refcount traffic) is larger here than the
  plan's Linux estimate suggested, and thread-local access in the drop path is a Mac-specific
  cost worth its own measurement.
- Property reads and the call path are next, as the plan's S0 items 1-3 say.

Raw `sample` output is not checked in (large; regenerate with the commands above).
