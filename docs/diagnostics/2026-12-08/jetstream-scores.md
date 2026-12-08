# JetStream does not score: the nightly is killed by its own wall limit (JETSTREAM-CRYPTO-TIMEOUT, step 1)

Owner: ATHENA. Date: 2026-12-08. Base: develop 99efe9193 (batch 196).

## Finding

The nightly JetStream run scores nothing because the periodic job gives it 1800 s and the full suite at the
engine's speed takes longer. It is not a hang and not a per-script limit.

Receipt (Atlas, nightly record `periodic/2026-12-07-02/stress/jetstream_hiwave-headless_per-js-head_20261207T051338.json`):
status `timeout`, `wall_s` 1800.7, exit -15 (SIGTERM from the driver), partial, 44 tests' progress events, load 1.7
before and 1.3 after (valid), 0 engine errors. Test start times of the last six: date-format-xparb-SP 1606.8 s,
date-format-tofte-SP 1628.0, crypto-sha1-SP 1668.9, crypto-md5-SP 1714.5, crypto-aes-SP 1759.1, crypto 1791.7.
Tests advance steadily (about 20-45 s each) and the run is killed at 1800 s wherever it is, which is why the
"stopped at" test moved between nights (crypto-aes-SP on 12-06, crypto on 12-07). `tools/stress/run.py`'s own
default for JetStream is 3600 s; the periodic job passes 1800 s.

## Why each test takes 20-60 s

JetStream's driver (`runnerCode`) runs all 120 iterations of a test in one synchronous script. Bare-engine time per
iteration, `cargo build --release -p rustkit-js --example jsbench`, develop 99efe9193, Windows box (relative, not
the Mac nightly's absolute numbers), pinned JetStream 2.2 @332d8ee1:

| test | ms / iteration | x120 |
|---|---|---|
| 3d-cube-SP | 197 | 24 s |
| 3d-raytrace-SP | 287 | 34 s |
| base64-SP | 345 | 41 s |
| crypto-aes-SP | 344 | 41 s |
| crypto-md5-SP | 461 | 55 s |
| crypto-sha1-SP | 472 | 57 s |
| date-format-tofte-SP | 512 | 61 s |
| date-format-xparb-SP | 251 | 30 s |
| n-body-SP | 175 | 21 s |
| regex-dna-SP | 63 | 7.5 s |
| string-unpack-code-SP | 91 | 11 s |
| tagcloud-SP | 271 | 33 s |
| Octane crypto | 293 | 35 s |

Stable across iterations (no iteration blows up). crypto-aes-SP under `RUSTKIT_VM_STATS=1`: 85M opcodes for 3
iterations; GetPropertyByValue 23.6% (it already has the js-perf2 fast path), Jump / JumpIfNotLessThan / Inc /
IncrementLoopIteration about 29%. About 13-15 ns per opcode: interpreter dispatch, no hot builtin. The gap to Chrome is
the JIT work (`docs/diagnostics/2026-11-15/jit_plan.md`).

## What this changes

1. Tooling (Atlas): give the periodic job's JetStream a limit that fits the full suite (the 44 tests seen at
   1800 s need roughly 1.5x to 2x that at today's speed; the exact figure comes from the first run that finishes).
2. Engine: the per-test interpreter cost is the real gap; it is the JIT plan, not a small fix.

## Not verified

- The in-page JetStream path on Windows: `run.py --suite jetstream --only 3d-cube-SP --engine hiwave-headless`
  times out here (200 s, and with `HIWAVE_STRESS_TURN_BUDGET_MS=300000`), and a nested-iframe + `blob:` script page
  never ran its iframe script. Not claimed as a bug; the Mac nightly runs the same path.
- No Chrome number was taken for the same files.
