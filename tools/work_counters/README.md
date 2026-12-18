# Work counters: the counter gate's input set (P4)

The perf-measurement track (owner, 2026-12-02) gates each batch on **deterministic work counters
over fixed inputs**. The same code on the same input counts the same numbers on every run, so a
gate can compare work instead of wall-clock time. With `RUSTKIT_WORK_COUNTERS=1`, parity-capture's
result and `jsbench --work-counters` carry the counters, numbers only:

- `bytecode_ops`
- `gc_allocations`, `gc_allocated_bytes`, `gc_collections`
- `gc_survivor_bytes`, `gc_peak_survivor_bytes`, `gc_final_live_bytes`
- `style_recalcs`, `elements_restyled`
- `layout_passes`, `boxes_laid_out`
- `display_lists`, `display_items`

jsbench reports only the interpreter and collector counters. `rustkit_engine::WorkCounters`
documents each one.

## The inputs

| input | what runs it | counters | why it is in the set |
|---|---|---|---|
| 26 campaign cases (`scripts/parity_lib.py` `BUILTINS + WEBSUITE + MICRO_TESTS`) | `parity-capture --html-file ... --run-inline-scripts` (`docs/diagnostics/2026-12-03/p4_work_counters_determinism.py`) | all | style, layout and display-list work of real pages; the app's own pages' scripts |
| 16 JetStream 2.2 workloads (the JIT plan's, `docs/diagnostics/2026-11-15/run_tiers.py`) | `jsbench --work-counters --iterations 3` (`docs/diagnostics/2026-12-03/p4_jsbench_counters.py`) | interpreter, collector | the interpreter's and collector's work on fixed programs |
| `ic_site_retention.js` | the same driver (its 17th workload) | interpreter, collector | dead prototypes behind long-lived inline-cache sites: #1532 kept them, #1544 freed them |
| `frame_churn/` (ten same-origin frames loaded and removed) | `frame_churn.py`: loopback, `HIWAVE_NESTED_CONTEXTS=1`, `--deterministic-clock` | all | dropped frames' realms: #1558 freed them, #1532 could keep them |

Rules:
- One process per input.
- A baseline and a candidate come from the same OS. For example, `settings` branches on
  `navigator.platform`.
- A counter that differs between two runs of the same input is UNSTABLE and not gated. The
  receipts list none (`docs/diagnostics/2026-12-03/`).
- `gc_peak_survivor_bytes` and `gc_final_live_bytes` are absolute figures, not differences.
- Counters are not timing. Wall-clock figures stay out of the gate. Peak RSS is reported beside
  the counters but judged coarsely and report-only (below), because it is not exact.

## Sensitivity variants (not inputs)

Each acceptance input has a variant that leaks on purpose, to show the input can see the leak it
is there for. Run them beside the input; they are not in the gate's set.

| variant | of | leaks | expected |
|---|---|---|---|
| `variants/ic_site_retention_kept.js` | `ic_site_retention.js` | each of the 64 sites keeps the first prototype it read (#1532's form) | `gc_final_live_bytes` up by the 64 kept prototypes and their payloads |
| `frame_churn/variant_kept.html` | `frame_churn/churn.html` | the page keeps each removed frame's window (#1558's form) | `gc_final_live_bytes` up by the ten frames' heaps |

Measured: `docs/diagnostics/2026-12-03/p4_sensitivity_variants.txt`.

## The gate, report-first (P5)

`run_set.py` runs every input once (one process each) and writes one JSON: each input's counters,
its process's peak resident set (`peak_rss_bytes`, from the kernel's rusage for that process),
and the machine (`host.py`: the same `hw_id` as tools/stress records (#1623), computed
read-only; it never makes the salt, so the gate writes nothing to the home directory).
A same-machine OS or core-count change is a warning. `compare.py` compares a base and a
candidate set from the same machine and refuses sets from two machines or without a hw_id
(exit 2). It prints each counter that moved and flags:

| flag | rule |
|---|---|
| regression / improvement | `bytecode_ops`, `gc_allocations`, `gc_allocated_bytes` beyond 0.5%; `gc_final_live_bytes`, `gc_peak_survivor_bytes` beyond 5% **and** 1 MB; `style_recalcs`, `elements_restyled`, `layout_passes`, `boxes_laid_out`, `display_lists`, `display_items` beyond 1%. jsbench's `load_<counter>` takes its counter's rule. **`gc_allocations` and `gc_allocated_bytes`** (and their `load_` forms) are flagged at 0.5% but fail `--strict` only past a looser rule: `gc_allocations` beyond +10%; `gc_allocated_bytes` beyond +10%, or beyond +5% and 10 MB. Smaller moves are report-only and ranked. Allocation volume is a symptom and live and survivor bytes are what matter, but churn that retains nothing shows only here. The acceptance replay's small real moves (delta-blue ±1.46%, Air +0.82%) would have blocked #1558, a fix that frees 41 MB. `gc_collections` and `gc_survivor_bytes` are listed, not flagged: they follow the collector's threshold policy |
| missing | an input or a counter in one set only, or an input that did not run |
| rss | peak RSS 25% **and** 64 MB above the base (report-only) |

**Report only:** the exit code is 0 whatever the flags, until the acceptance replay (#1532,
#1544, #1558; `docs/diagnostics/2026-12-03/p4_counter_gate_acceptance.md`, added by #1624) shows the gate
catches them with no false flags base-vs-base. That replay passed on 2026-12-03: the gate flags
all three on the retention and frame-churn inputs, gives 0 flags on all six base-vs-base pairs,
and stays quiet on the campaign pages (gate store `runs/p4-acceptance-replay/`). `--strict`
exits 1 on a gated regression or a missing input or counter. It is not wired into the batch gate
(gate.py); the gate agent does that.

```
python3 tools/work_counters/run_set.py --capture target/parity/parity-capture \
    --jsbench target/parity/examples/jsbench --suites <JetStream 2.2 checkout> --label base --out base.json
# ... the same with the candidate's binaries, --label cand --out cand.json, on the same machine
python3 tools/work_counters/compare.py base.json cand.json [--all] [--json report.json]
```

Base-vs-base on the MacBook (the same binaries, two sets): no flags; receipt in
`docs/diagnostics/2026-12-03/p5_counter_gate_base_vs_base.txt`.

The receipts' own drivers (each input twice, for determinism):

```
cargo build --profile parity -p parity-capture
cargo build --profile parity -p rustkit-js --example jsbench
python3 docs/diagnostics/2026-12-03/p4_work_counters_determinism.py . target/parity/parity-capture --run-inline-scripts
python3 docs/diagnostics/2026-12-03/p4_jsbench_counters.py --suites <JetStream 2.2 checkout> --jsbench target/parity/examples/jsbench
python3 tools/work_counters/frame_churn.py --capture target/parity/parity-capture
```
