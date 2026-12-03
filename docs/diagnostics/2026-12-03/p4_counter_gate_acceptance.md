# P4 counter gate: acceptance cases #1532, #1544, #1558 (note for Atlas and the gate agent)

The counter gate must flag three known memory movers. Their commits predate the counters (#1617,
#1621, #1622), so this note covers three things: which counters would catch each, whether the gate's
current inputs can show it at all, and how to replay the old commit pairs with the counters
patched in.

| PR | pair (parent -> merge) | what it changed | counters that move | moves on today's input set? |
|---|---|---|---|---|
| #1532 IC-MONO (ic-mono, ic-hit) | `455de1e4 -> 171529d8` | a read site holds its first shape **strongly**, and so that shape's prototype | **`gc_survivor_bytes` up, `gc_peak_survivor_bytes` up** (dead prototypes and their payloads are kept; with iframes, whole realms). `gc_collections` may shift (the threshold follows the live heap). `bytecode_ops`, `gc_allocations` and `gc_allocated_bytes` stay the same: the hit path changes no opcodes and allocates nothing | **No.** The 26 campaign pages and the 16 JetStream workloads build no prototypes that die while a long-lived site saw them, and load no iframes |
| #1544 IC-POLY-REGRESS (ic-weak-mono) | `5f42fa20 -> 9c73a2ec` | the site holds the shape **weakly** again (a clone of the entry's own `WeakShape`; no new allocation) | the reverse of #1532: **survivor counters back down** to the pre-#1532 level on the same input; allocations unchanged | **No**, for the same reason |
| #1558 REALM-LEAK-FIX (proto-transition-weak, `dropEventProto`) | `000dc06e -> 3951f49f` | a dropped frame's realm is collected: the root shape's prototype-transition cache is keyed by address, and the bindings null the realm's `eventProtos` slot | **`gc_survivor_bytes` and `gc_peak_survivor_bytes` down sharply** on any input that drops frames (each dropped realm and its DOM stop surviving); `gc_collections` likely down; **`bytecode_ops` slightly up** (`__rk.dropEventProto` runs once per dropped frame) | **No**: no input loads and drops a frame |

## What the counters do not see

The 14.0 -> 5.8 GB figure for #1558 is process memory. The counters see only the Boa GC heap: the
bytes each collection left alive. #1558's own notes leave ~1 GB per Speedometer iteration of
non-GC heap unattributed, and no counter here covers it. A process peak-RSS reading next to the
counters would, but RSS varies between runs, so it can't be gated the same way.

## Two inputs the gate needs to flag these (proposed)

1. **IC site retention, JS only** (#1532 and #1544): `p4_ic_site_retention_workload.js` here, a
   JetStream-style `Benchmark` for `jsbench --work-counters`. There are 64 long-lived read sites.
   Each round, every site reads one object whose fresh prototype carries a 2,000-object payload,
   then drops it, and 300 prototype transitions force a prune, mirroring `ic_site_retention.rs`.
   - Expected: on `171529d8`, `gc_survivor_bytes` grows by roughly the 64 retained payloads per
     collection. On `455de1e4` and `9c73a2ec` they are freed.
   - On develop today, run twice at #1622's head (`--iterations 3`): identical,
     `bytecode_ops 21,583,050`, `gc_allocations 1,557,699`, `gc_collections 3`,
     `gc_survivor_bytes 1,337,488`, `gc_peak_survivor_bytes 539,584`. The payloads are freed;
     64 retained payloads would add roughly 10+ MB per collection.
2. **Frame churn, through parity-capture** (#1558, and #1532's realm form): a page that loads and
   removes ten same-origin iframes, each building a 20,000-object array and reading one object
   back through a parent-side site (`p4_frame_churn/`).
   - It needs `HIWAVE_NESTED_CONTEXTS=1` and a loopback `--url`. With `--html-file` the child
     frames did not load (bytecode ops grew by only ~2.7k).
   - Tried at #1621's head over a loopback server, twice (the page without its header comment):
     identical counters,
     `bytecode_ops 5,092,657` and `gc_allocations 499,019` (the frames ran).
   - **But only one collection ran, early in the load.** The 64 MiB threshold floor (#1577,
     after these PRs) leaves a 50 MB page with no collection after the frames die, so the
     survivor counters cannot see what the frames left. Two fixes are proposed below; either one
     is enough.

## Making survivors visible on a short input (proposed, small)

- **(a) One final collection** inside `capture()` while the view still lives, only with the
  counters on: `boa_gc::force_collect()` after the settle, before the result is read. Report its
  survivors as `gc_final_live_bytes`. That is the live GC heap at the end of the page: the most
  direct leak measure, and deterministic.
- **(b) The inputs allocate past the threshold.** This is fragile: the threshold policy itself
  moves.

I'd do (a); it's a few lines in parity-capture and jsbench. It isn't in #1621 so as not to grow
that PR; say if you want it there.

## Replaying the old pairs (verified by a dry-run cherry-pick, no build)

At the six old commits boa_gc is **not vendored**: it was vendored as published on 11-30, after
3951f49f (`8ddd04bf6`). The `gc-epoch` and `gc-threshold-policy` patches came later still and
must **not** be replayed: the threshold policy changes when collections run.

For each commit C in `455de1e4 171529d8 5f42fa20 9c73a2ec 000dc06e 3951f49f`:

```
git worktree add --detach <dir> C
git cherry-pick --no-commit 8ddd04bf6      # vendor boa_gc as published + [patch.crates-io]
#   conflict in Cargo.toml only: keep C's exclude list plus "third_party/boa_gc", add the boa_gc patch line
git cherry-pick --no-commit d004b5e2e 5208d5f47 99ad04974   # #1617 (bytecode ops)
git cherry-pick --no-commit 103695582 aa87beff3             # #1621 (this work)
#   conflicts in third_party/boa_engine/PATCHES.md and third_party/boa_gc/PATCHES.md only (docs: take either side)
cargo build --profile parity -p parity-capture
git cherry-pick --no-commit ce1735cf5 46a63eafe             # #1622 (jsbench --work-counters)
cargo build --profile parity -p rustkit-js --example jsbench
```

Dry run onto `455de1e4`: every code file applied cleanly. Only `Cargo.toml` and the two
`PATCHES.md` conflicted; boa_gc's counter hunks apply to the as-published file. The counting
points all exist at these commits: `layout_visits`, `time_stage`, `compute_style_for_element`'s
cascade count, `append_select_popup`'s display-list tail, and `lay_out_document_pass`'s passes.
I did not build or run any replay.

Then, per pair, run inputs 1 and 2 (and the usual set as a no-move control) on parent and head,
one process per input. Gate on any change. Expected:

- #1532 raises the survivor counters on input 1 (and on 2, if the realm reaches a parent site).
- #1544 lowers them back.
- #1558 lowers them sharply on input 2.
- None of the three moves the campaign pages or the 16 JetStream workloads, except through
  `gc_collections` and the survivors where those workloads keep dead prototypes. That is a
  useful no-false-alarm control.

All runs of a pair must be on the same OS: `settings` branches on `navigator.platform` (#1621's
receipt).
