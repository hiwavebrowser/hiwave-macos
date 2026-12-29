# sg-bench

Runs workload files through engine commands and appends one JSONL line per (workload, engine) run; builds the per-operation table from
the lines. Measurement tooling for the sg engine track (see the `sg-*` crates); it needs no engine of its own, only a command per engine.

- `bench.py`: the runner. An engine is a command that runs one workload file and prints, as its last output line, JSON with `iteration_ms`
  (and optionally `work_counters`). `crates/rustkit-js/examples/jsbench.rs` and `docs/diagnostics/2026-11-15/jsbench.mjs` already do.
  `steady_ms` is the median of iterations 2..N. It refuses to start when the disk holding `--out` has less than `--min-free-gb` free.
- `table.py`: net ns per loop turn above `empty_loop`, and the ratio to a base engine.
- `micro/`: the nine micro-operation workloads (allocation, property read/write, array index, prototype method, calls, arithmetic),
  2M loop turns per iteration, from the 2026-11-15 JIT plan.
- `test_bench.py`: the tests (fake engines; run by `scripts/tests/test_sg_bench_tool.py`).

```
python3 tools/sg-bench/bench.py --out results.jsonl --min-free-gb 40 \
    --engine boa='target/release/examples/jsbench --iterations 5 {file}' \
    --engine v8-interp='node --jitless docs/diagnostics/2026-11-15/jsbench.mjs --iterations 7 {file}' \
    tools/sg-bench/micro/*.js
python3 tools/sg-bench/table.py results.jsonl --base v8-interp boa
```

Counters decide; wall-clock is only reported. First run of the micro set on develop `a52125911` (Linux x86_64, release build, Node 24.22.2
`--jitless` as the V8 interpreter): the fork's cost per loop turn above an empty loop is 1.6x a V8 Ignition turn for local arithmetic, 3.1x
for an array read, 4.3x for an own-property read, 3.3x for a write, 7.9x for a method call, 9.3x for a prototype-method read (49x before the
prototype cache), 10.4x for an empty call and 10.6x for an object literal. The V8 side of a cheap operation is a few ms of 2M turns, so its
ratio carries about 30% noise.
