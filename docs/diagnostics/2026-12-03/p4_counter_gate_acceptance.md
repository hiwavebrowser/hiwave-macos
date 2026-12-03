# P4 counter gate: acceptance cases #1532, #1544, #1558 (note for Atlas and the gate agent)

The counter gate must flag three known memory movers. Their commits predate the counters (#1617,
#1621, #1622), so this note covers which counters would catch each, which gate inputs show it,
and how to replay the old commit pairs with the counters patched in. The inputs are in
`tools/work_counters/` (its README lists the whole input set and the rules).

| PR | pair (parent -> merge) | what it changed | counters that move | input that shows it |
|---|---|---|---|---|
| #1532 IC-MONO (ic-mono, ic-hit) | `455de1e4 -> 171529d8` | a read site holds its first shape **strongly**, and so that shape's prototype | **`gc_final_live_bytes` up** (dead prototypes and their payloads are kept; with iframes, whole realms); `gc_survivor_bytes` / `gc_peak_survivor_bytes` up where a collection runs after the objects die; `gc_collections` may shift (the threshold follows the live heap). `bytecode_ops`, `gc_allocations` and `gc_allocated_bytes` stay the same: the hit path changes no opcodes and allocates nothing | `ic_site_retention.js` (jsbench); frame churn if a parent-side site saw a frame's object |
| #1544 IC-POLY-REGRESS (ic-weak-mono) | `5f42fa20 -> 9c73a2ec` | the site holds the shape **weakly** again (a clone of the entry's own `WeakShape`; no new allocation) | the reverse of #1532: **`gc_final_live_bytes` and the survivor counters back down** to the pre-#1532 level; allocations unchanged | `ic_site_retention.js` |
| #1558 REALM-LEAK-FIX (proto-transition-weak, `dropEventProto`) | `000dc06e -> 3951f49f` | a dropped frame's realm is collected: the root shape's prototype-transition cache is keyed by address, and the bindings null the realm's `eventProtos` slot | **`gc_final_live_bytes` down sharply** on any input that drops frames (each dropped realm and its DOM stop being alive); **`bytecode_ops` slightly up** (`__rk.dropEventProto` runs once per dropped frame) | frame churn (parity-capture, loopback) |

None of the 42 earlier inputs (26 campaign pages, 16 JetStream workloads) shows any of the three:
none keeps dead prototypes behind a long-lived read site, and none drops a frame. They stay in the
set as the no-false-alarm control.

## The two inputs added for these (in the gate set now, #1622)

1. **IC site retention, JS only** (#1532 and #1544): `tools/work_counters/ic_site_retention.js`,
   a JetStream-style `Benchmark`, the jsbench driver's 17th workload
   (`docs/diagnostics/2026-12-03/p4_jsbench_counters.py`). There are 64 long-lived read sites.
   Each round, every site reads one object whose fresh prototype carries a 2,000-object payload,
   then drops it, and 300 prototype transitions force a prune, mirroring `ic_site_retention.rs`.
   - On develop today (#1622's head, `--iterations 3`, twice, identical; `p4_jsbench_counters.txt`):
     `bytecode_ops 21,583,050`, `gc_allocations 1,557,699`, `gc_collections 3`,
     `gc_survivor_bytes 1,337,488`, `gc_peak_survivor_bytes 539,584`,
     **`gc_final_live_bytes 377,520`**. The payloads are freed.
   - Expected on `171529d8`: `gc_final_live_bytes` up by roughly the 64 retained payloads
     (64 x 2,000 objects, roughly 10 MB). Back down on `455de1e4` and `9c73a2ec`.
   - The detector works on this input: `variants/ic_site_retention_kept.js`, where each site
     keeps the first prototype it read on purpose, reads **`gc_final_live_bytes 13,739,680`**
     (+13.4 MB, ~36x); here the survivor counters move too (`p4_sensitivity_variants.txt`).
2. **Frame churn, through parity-capture** (#1558, and #1532's realm form):
   `tools/work_counters/frame_churn/` loads and removes ten same-origin iframes, each building a
   20,000-object array and reading one object back through a parent-side site.
   `tools/work_counters/frame_churn.py` serves it on loopback and captures it with
   `HIWAVE_NESTED_CONTEXTS=1` (with `--html-file` the child frames do not load).
   - On develop today (#1621's head, twice, identical; `p4_frame_churn_counters.txt`):
     `bytecode_ops 5,092,657`, `gc_allocations 499,019`, `gc_collections 1`,
     `gc_survivor_bytes 963,736`, **`gc_final_live_bytes 2,559,192`**.
   - The detector works on this input: `frame_churn/variant_kept.html`, which keeps each removed
     frame's window, reads
     **`gc_final_live_bytes 44,636,624`** (+42 MB, ~17x), while `gc_survivor_bytes` and
     `gc_peak_survivor_bytes` stay at 963,736. The only ordinary collection runs early in the
     load, before any frame is removed (the 64 MiB threshold floor, #1577), so without the final
     collection the counters could not see a realm leak here.

## `gc_final_live_bytes` (#1621, coordinator decision 2)

With the counters on, a capture reads its counters, then runs one full collection while its view
still lives (after every output), and reports the bytes left alive. jsbench does the same after
its iterations. It is absent when no final collection ran (a failed capture, the WPT path), so a
gate never reads a missing collection as a drop to 0. It is an absolute figure, not a difference.
Stable on all 26 campaign cases, the 17 jsbench workloads and frame churn (receipts in
`docs/diagnostics/2026-12-03/`).

## Process memory: a coarse, report-first peak-RSS check (proposed; coordinator decision 4)

#1558's 14.0 -> 5.8 GB is process memory. The GC counters see only the Boa heap. The ~1 GB of
non-GC heap per Speedometer iteration that #1558 left unattributed, and any Rust-side leak (DOM,
layout, images, fonts), need a process figure. RSS is not exact (allocator caching, page reclaim,
the OS), so it gets a coarse check next to the counters and is not compared like them:

- **What:** the peak resident set of each gate input's process, read the same way on both arms:
  `getrusage(RUSAGE_SELF).ru_maxrss` printed by parity-capture and jsbench as `peak_rss_bytes`
  **outside** `work_counters` (bytes on macOS, KiB on Linux), or `/usr/bin/time -l` around the
  process until they print it.
- **Step:** flag an input whose candidate peak is **25% or more** above its baseline **and** at
  least 64 MB above it. The absolute floor keeps small inputs (the campaign pages sit near the
  process's fixed footprint) from flagging on allocator noise.
- **Report-first:** a flag goes in the batch report with both figures; it does not fail the batch.
  After a few batches of baseline-vs-baseline data (the same binary run twice), make it blocking
  only if its false-flag rate is about zero.
- **Inputs that can show it:** frame churn and the jsbench workloads are small (tens of MB). A
  #1558-class leak compounds over repetition (~1.2 GB per Speedometer iteration), so add a
  heavier variant for RSS only: frame churn at 50 frames (`frame_churn.py --page`), or the weekly
  stress run's Speedometer peak RSS (`tools/stress`) as the report.
- **Same machine, same OS, interleaved arms**, as for the counters.

Not built yet: `peak_rss_bytes` is a few lines in each harness; say if you want it in this track.

## Replaying the old pairs (dry-run cherry-pick verified; build verified at 455de1e4)

At the six old commits boa_gc is **not vendored**: it was vendored as published on 11-30, after
3951f49f (`8ddd04bf6`). The `gc-epoch` and `gc-threshold-policy` patches came later still and
must **not** be replayed: the threshold policy changes when collections run.

The commits to replay (code only; merges and receipt-only commits are left out):

| PR | commits |
|---|---|
| boa_gc vendored as published | `8ddd04bf6` |
| #1617 bytecode ops | `d004b5e2e 5208d5f47 99ad04974 9417ec5cc` (the last: R1 nits, a doc comment and the vm-stats flush's check order; no count changes) |
| #1621 engine and GC counters | `103695582 aa87beff3` |
| #1621 gc_final_live_bytes | `b3bb8315e 6611b7bd3` |
| #1621 gc_final_live_bytes absent when not run | `2aa1fbdbf 3dc761b47` |
| #1622 jsbench --work-counters | `ce1735cf5 46a63eafe` |
| #1622 Date new.target, TZ=UTC, jsbench gc_final_live_bytes | `644d1b727 644cf4f8f` |

For each commit C in `455de1e4 171529d8 5f42fa20 9c73a2ec 000dc06e 3951f49f`:

```
git worktree add --detach <dir> C && cd <dir>
git cherry-pick --no-commit 8ddd04bf6
#   conflict in Cargo.toml only: keep C's exclude list plus "third_party/boa_gc"
#   (not third_party/regress, which C lacks) and add `boa_gc = { path = "third_party/boa_gc" }`
#   to [patch.crates-io]; then `git add Cargo.toml && git cherry-pick --quit`
for c in d004b5e2e 5208d5f47 99ad04974 9417ec5cc 103695582 aa87beff3 b3bb8315e 6611b7bd3 \
         2aa1fbdbf 3dc761b47 ce1735cf5 46a63eafe 644d1b727 644cf4f8f; do
  git cherry-pick --no-commit $c
  #   5208d5f47 conflicts in third_party/boa_engine/PATCHES.md, aa87beff3 in
  #   third_party/boa_gc/PATCHES.md (docs only: `git checkout --theirs -- <file> && git add <file>`);
  #   after any conflict: `git cherry-pick --quit` before the next pick
done
cargo build --profile parity -p parity-capture
cargo build --profile parity -p rustkit-js --example jsbench
```

Dry run onto `455de1e4`: every code file applied cleanly; only `Cargo.toml` and the two
`PATCHES.md` files conflicted. With those resolved as above, both builds succeeded at
`455de1e4` (parity profile, MacBook, macOS arm64). The other five commits were not built.

**Smoke run on that `455de1e4` replay** (the parent of #1532; one MacBook, each input twice,
identical both times):

| input | `gc_final_live_bytes` | `gc_collections` | `gc_survivor_bytes` | `gc_peak_survivor_bytes` | `bytecode_ops` |
|---|---|---|---|---|---|
| ic-site-retention (`--iterations 3`) | 7,679,616 | 21 | 198,178,336 | 18,039,312 | 21,586,122 |
| frame churn | 43,678,840 | 12 | 114,488,304 | 32,686,400 | 5,143,839 |

Develop today reads 377,520 and 2,559,192 bytes for these. So at `455de1e4`, before #1558, the
dropped frames' realms are still alive at the end (~43.7 MB, the same as the kept-windows variant
on develop). The IC workload's dead prototypes are partly alive too, likely through the strongly
keyed prototype-transition cache that #1558 made weak. This is a hypothesis; the replay will show
it. `gc_collections` differs from develop because the threshold policy (#1577) is not replayed.
So **judge each pair against its own parent, never against develop's figures**, and expect
#1532's move on ic-site-retention to sit on top of this pre-#1558 baseline, not on top of zero.

Then, per pair, on parent and head, one process per input, same machine and OS:

```
# from a checkout of this branch (the tools and drivers; they work with any binary):
python3 docs/diagnostics/2026-12-03/p4_jsbench_counters.py --suites <JetStream 2.2 checkout> \
    --jsbench <replay>/target/parity/examples/jsbench --iterations 3      # incl. ic-site-retention
python3 tools/work_counters/frame_churn.py --capture <replay>/target/parity/parity-capture
python3 docs/diagnostics/2026-12-03/p4_work_counters_determinism.py <replay> \
    <replay>/target/parity/parity-capture --run-inline-scripts             # the control
```

Gate on any change. Expected:

- #1532 raises `gc_final_live_bytes` on ic-site-retention (and on frame churn, if the realm
  reaches a parent site).
- #1544 lowers it back.
- #1558 lowers `gc_final_live_bytes` sharply on frame churn and raises `bytecode_ops` slightly.
- None of the three moves the campaign pages or the 16 JetStream workloads, except through the
  GC counters where those workloads keep dead prototypes: the no-false-alarm control.

All runs of a pair must be on the same OS. The counters depend on the host OS where a page
branches on it: `settings` counts 145,101 bytecode ops on macOS and 143,897 on Windows, the whole
gap being its `navigator.platform` test (measured in #1621's receipt). Every receipt records its
machine.
