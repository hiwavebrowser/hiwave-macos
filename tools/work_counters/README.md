# Work counters: the counter gate's input set (P4)

The perf-measurement track (Pete, 2026-12-02) gates each batch on **deterministic work counters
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
- Counters are not timing. Wall-clock and memory figures stay out of the gate's comparison; see
  the peak-RSS proposal in the acceptance note,
  `docs/diagnostics/2026-12-03/p4_counter_gate_acceptance.md` (added by #1624, stacked on this
  PR; not on this branch until that lands).

## Sensitivity variants (not inputs)

Each acceptance input has a variant that leaks on purpose, to show the input can see the leak it
is there for. Run them beside the input; they are not in the gate's set.

| variant | of | leaks | expected |
|---|---|---|---|
| `variants/ic_site_retention_kept.js` | `ic_site_retention.js` | each of the 64 sites keeps the first prototype it read (#1532's form) | `gc_final_live_bytes` up by the 64 kept prototypes and their payloads |
| `frame_churn/variant_kept.html` | `frame_churn/churn.html` | the page keeps each removed frame's window (#1558's form) | `gc_final_live_bytes` up by the ten frames' heaps |

Measured: `docs/diagnostics/2026-12-03/p4_sensitivity_variants.txt`.

```
cargo build --profile parity -p parity-capture
cargo build --profile parity -p rustkit-js --example jsbench
python3 docs/diagnostics/2026-12-03/p4_work_counters_determinism.py . target/parity/parity-capture --run-inline-scripts
python3 docs/diagnostics/2026-12-03/p4_jsbench_counters.py --suites <JetStream 2.2 checkout> --jsbench target/parity/examples/jsbench
python3 tools/work_counters/frame_churn.py --capture target/parity/parity-capture
```
