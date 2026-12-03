# P4 counter gate: the acceptance replay of #1532, #1544 and #1558 (receipt)

The counter gate had to flag three known memory movers before it may go `--strict`. This is the
replay of the three old commit pairs with the counters patched in. It was run as
`p4_counter_gate_acceptance.md` describes, and judged with #1629's `compare.py`. Each head is
compared with its own parent only. The old commits predate later GC policy changes, so they
cannot be compared with develop's figures.

## What ran

- **Machine:** the gate's Mac Studio (Mac17,14, arm64, 18 cores, macOS 27.2.1; `host.py` records the Darwin version, 27.2.0). Every run and
  both sides of every comparison ran on it: `hw_id` 11a3a82a15e45f2f, from `host.py`'s keyed hash.
- **When:** 2026-12-02 23:43 to 2026-12-03 00:14 ET. The machine was shared with functional batch work,
  which is fine for counts.
- **The six commits:**

  | PR | parent | head |
  |---|---|---|
  | #1532 | `455de1e4` | `171529d8` |
  | #1544 | `5f42fa20` | `9c73a2ec` |
  | #1558 | `000dc06e` | `3951f49f` |

- **Pick list**, cherry-picked `--no-commit` onto each commit in this order:
  - `8ddd04bf6` (boa_gc vendored as published, without the epoch or threshold-policy patches);
  - #1617: `d004b5e2e 5208d5f47 99ad04974`;
  - #1621: `103695582 aa87beff3 b3bb8315e 6611b7bd3 2aa1fbdbf 3dc761b47`;
  - #1622: `ce1735cf5 46a63eafe 644d1b727 644cf4f8f`.

  The expected conflicts were resolved as the acceptance note says: `Cargo.toml` on `8ddd04bf6`
  (C's exclude list plus `third_party/boa_gc`, and the `boa_gc` patch line), and the two
  `PATCHES.md` files on `5208d5f47` and `aa87beff3` (the incoming side).
- **Build:** release profile, not parity, so the builds could reuse a warm target. Parent and
  head always use the same profile, and the counters are counts, not timings.

  ```
  cargo build --release -p parity-capture
  cargo build --release -p rustkit-js --example jsbench
  ```

  All six commits built; there are 12 binaries.
- **Tools and drivers:** from #1624 at `307d89d21`, with Python 3.11. One process per input, and
  every input ran twice per commit:

  ```
  python3 docs/diagnostics/2026-12-03/p4_jsbench_counters.py --suites <JetStream 2.2> \
      --jsbench <replay>/target/release/examples/jsbench --iterations 3   # 16 workloads + ic-site-retention
  python3 tools/work_counters/frame_churn.py --capture <replay>/target/release/parity-capture
  python3 docs/diagnostics/2026-12-03/p4_work_counters_determinism.py <replay> \
      <replay>/target/release/parity-capture --run-inline-scripts      # the 26 campaign cases
  ```

- **Judge:** #1629's `tools/work_counters/compare.py` at `7dd3b2ba2`.
  - The drivers above print their own JSON lines, so a small adapter, kept with the gate (not in
    this repository), turned each commit's output into two counter sets in `run_set.py`'s
    format: 44 inputs each (26 `campaign/<case>`, 17 `jsbench/<workload>`, `frame-churn`).
  - Run 2 is run 1 with the drivers' per-counter differences applied. The adapter checks every
    difference against run 1's value.
  - No peak RSS was taken; it is null on both sides, and `compare.py` skips it.

  ```
  python3 tools/work_counters/compare.py <parent>.run1.json <head>.run1.json   # per pair
  python3 tools/work_counters/compare.py <commit>.run1.json <commit>.run2.json # base vs base
  ```

## compare.py, per pair (parent vs head)

Verbatim except that the per-row lines between the header and the flags are left out (135, 135
and 175 rows). `-L2` is the label of the final pick list above.

```
counter gate (report only): 455de1e4-L2 run 1 vs 171529d8-L2 run 1 on hw_id 11a3a82a15e45f2f (27.2.0 arm64)
44 inputs, 572 counters compared, 135 moved
flags: 3
  improvement jsbench/delta-blue                           gc_allocations             139553 -> 137512 (-1.46%)
  regression  jsbench/ic-site-retention                    gc_final_live_bytes        7679616 -> 27507888 (+258.19%)
  regression  jsbench/ic-site-retention                    gc_peak_survivor_bytes     18039312 -> 36605288 (+102.92%)

counter gate (report only): 5f42fa20-L2 run 1 vs 9c73a2ec-L2 run 1 on hw_id 11a3a82a15e45f2f (27.2.0 arm64)
44 inputs, 572 counters compared, 135 moved
flags: 3
  regression  jsbench/delta-blue                           gc_allocations             137512 -> 139553 (+1.48%)
  improvement jsbench/ic-site-retention                    gc_final_live_bytes        27507888 -> 7679616 (-72.08%)
  improvement jsbench/ic-site-retention                    gc_peak_survivor_bytes     36605288 -> 18039312 (-50.72%)

counter gate (report only): 000dc06e-L2 run 1 vs 3951f49f-L2 run 1 on hw_id 11a3a82a15e45f2f (27.2.0 arm64)
44 inputs, 572 counters compared, 175 moved
flags: 5
  improvement frame-churn                                  gc_final_live_bytes        43678888 -> 2444888 (-94.40%)
  improvement frame-churn                                  gc_peak_survivor_bytes     32687264 -> 6365744 (-80.53%)
  regression  jsbench/Air                                  gc_allocations             1233104 -> 1243168 (+0.82%)
  improvement jsbench/ic-site-retention                    gc_final_live_bytes        7679616 -> 360072 (-95.31%)
  improvement jsbench/ic-site-retention                    gc_peak_survivor_bytes     18039312 -> 567912 (-96.85%)
```

### The two target inputs, every GC counter and bytecode ops

| pair | input | counter | parent | head | change |
|---|---|---|---|---|---|
| #1532 | ic-site-retention | gc_final_live_bytes | 7,679,616 | 27,507,888 | +258.19% |
| #1532 | ic-site-retention | gc_peak_survivor_bytes | 18,039,312 | 36,605,288 | +102.92% |
| #1532 | ic-site-retention | gc_survivor_bytes (report-only) | 198,178,336 | 339,697,904 | +71.41% |
| #1532 | ic-site-retention | gc_collections (report-only) | 21 | 19 | |
| #1532 | ic-site-retention | bytecode_ops | 21,586,122 | 21,586,122 | 0 |
| #1532 | frame-churn | gc_final_live_bytes | 43,678,840 | 43,764,304 | +0.20% |
| #1532 | frame-churn | gc_peak_survivor_bytes | 32,686,400 | 32,997,376 | +0.95% |
| #1532 | frame-churn | bytecode_ops | 5,143,839 | 5,143,839 | 0 |
| #1544 | ic-site-retention | gc_final_live_bytes | 27,507,888 | 7,679,616 | -72.08% |
| #1544 | ic-site-retention | gc_peak_survivor_bytes | 36,605,288 | 18,039,312 | -50.72% |
| #1544 | ic-site-retention | gc_survivor_bytes (report-only) | 339,697,904 | 198,178,336 | -41.66% |
| #1544 | ic-site-retention | gc_collections (report-only) | 19 | 21 | |
| #1544 | frame-churn | gc_final_live_bytes | 43,764,304 | 43,678,888 | -0.20% |
| #1544 | frame-churn | gc_peak_survivor_bytes | 32,997,376 | 32,687,264 | -0.94% |
| #1558 | frame-churn | gc_final_live_bytes | 43,678,888 | 2,444,888 | -94.40% |
| #1558 | frame-churn | gc_peak_survivor_bytes | 32,687,264 | 6,365,744 | -80.53% |
| #1558 | frame-churn | gc_survivor_bytes (report-only) | 114,490,472 | 61,688,192 | -46.12% |
| #1558 | frame-churn | gc_collections (report-only) | 12 | 16 | |
| #1558 | frame-churn | bytecode_ops | 5,143,839 | 5,141,626 | -0.04% |
| #1558 | ic-site-retention | gc_final_live_bytes | 7,679,616 | 360,072 | -95.31% |
| #1558 | ic-site-retention | gc_peak_survivor_bytes | 18,039,312 | 567,912 | -96.85% |
| #1558 | ic-site-retention | gc_collections (report-only) | 21 | 259 | |

What the pairs show:

- **#1532** is flagged on ic-site-retention.
- **#1544** is flagged on the same input, and its survivor counters return byte for byte to
  #1532's parent values.
- **#1558** is flagged on frame churn and on ic-site-retention. The ic-site-retention move
  supports the note's guess that the strongly keyed prototype-transition cache kept the dead
  prototypes alive.
- **Frame churn on #1532 and #1544** moves less than 1% and is not flagged. Both parents
  already keep about 43.7 MB of dropped frames alive, because #1558 had not landed yet.
- **The 26 campaign cases** move in every pair, by at most 0.34%:
  - #1532: `campaign/about` gc_final_live_bytes 2,312,440 → 2,320,248, +0.338%;
  - #1544: the reverse;
  - #1558: at most +0.045%, `campaign/backgrounds` gc_allocations 26,670 → 26,682.

  None is flagged.
- **bytecode_ops** moves only for #1558, by -0.04% on frame churn and less than 0.05% on the
  campaign cases. That is under the 0.5% rule.

### Allocations on delta-blue and Air (why gc_allocations becomes report-only under `--strict`)

| pair | input | gc_allocations | change | gc_allocated_bytes | change |
|---|---|---|---|---|---|
| #1532 | jsbench/delta-blue | 139,553 → 137,512 | -1.46% (flag) | 14,310,424 → 14,262,648 | -0.33% |
| #1532 | jsbench/Air | 1,233,104 → 1,232,850 | -0.02% | 132,457,040 → 132,450,288 | -0.01% |
| #1544 | jsbench/delta-blue | 137,512 → 139,553 | +1.48% (flag) | 14,262,648 → 14,310,424 | +0.33% |
| #1544 | jsbench/Air | 1,232,850 → 1,233,104 | +0.02% | 132,450,288 → 132,457,040 | +0.01% |
| #1558 | jsbench/delta-blue | 139,553 → 139,553 | 0 | 14,310,424 → 14,310,424 | 0 |
| #1558 | jsbench/Air | 1,233,104 → 1,243,168 | +0.82% (flag) | 132,457,040 → 132,626,408 | +0.13% |

These are real moves:

- They are the same in both runs of every commit, and #1544's move on delta-blue is the exact
  reverse of #1532's.
- They follow the GC changes: when collections run, and what a retained shape keeps alive. They
  are not changes in the work the code does.

The allocation count crosses the 0.5% rule on these workloads, while gc_allocated_bytes stays
under it (delta-blue ±0.33%, Air +0.13%). An absolute floor would not have helped: Air's
+10,064 allocations would clear a 5,000 floor. Under `--strict`, gc_allocations is report-only,
and gc_allocated_bytes keeps the 0.5% rule.

**Superseded:** the final rule is #1629 @ 031fa689. Both allocation counters are flagged at 0.5%,
but under `--strict` they block only beyond +10% (`gc_allocated_bytes` also beyond +5% and
10 MB). Every move in the table above stays report-only under it.

## compare.py, base vs base (each commit's run 1 vs run 2)

| commit | counters compared | moved | flags |
|---|---|---|---|
| 455de1e4 | 572 | 0 | 0 |
| 171529d8 | 572 | 0 | 0 |
| 5f42fa20 | 572 | 0 | 0 |
| 9c73a2ec | 572 | 0 | 0 |
| 000dc06e | 572 | 0 | 0 |
| 3951f49f | 572 | 2 | 0 |

At `3951f49f`, #1558's head, frame churn's two runs differed by about 110 bytes:

```
frame-churn   gc_final_live_bytes     2444888     2444776   -0.00%
frame-churn   gc_survivor_bytes      61688192    61688072   -0.00%
```

- That is 112 and 120 bytes, far under the 5% and 1 MB rule for gc_final_live_bytes.
  gc_survivor_bytes is report-only. No flag.
- Every other input at every commit counted the same twice, including the 26 campaign cases and
  all 17 jsbench workloads. Frame churn is therefore not exactly deterministic once #1558's fix
  is in.
- Whatever makes the two runs differ is not identified. It would matter only if the rule's
  floor were ever lowered toward bytes.

## Not done here

- The replay used the release profile, not parity.
- No peak RSS was taken.
- The heavier sensitivity variants (`variant_kept.html`, `ic_site_retention_kept.js`) were not
  replayed.
- The first replay stack, before `2aa1fbdbf 3dc761b47` and #1622's last two commits, ran only
  the #1532 pair. Its survivor counters match the figures above.
