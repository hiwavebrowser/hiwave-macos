# Striped Gorilla ARM64 JIT, Polymorphic Inline Caches & Browser Stress Benchmarks

- **Date**: 2026-12-29
- **Branch**: `feat/sg-arm64-jit` (branched from `develop` at `512e59c85`, tag `V1.8.0`)
- **Host**: Apple M2 Max, 12 cores, 32 GB RAM, macOS arm64 (`Darwin 27.2.0`)
- **Pinned Chrome Reference**: Chrome for Testing `148.0.7778.216` (`mac_arm`)
- **Pinned V8 Reference**: Node `v25.8.1` (`--no-sparkplug --no-maglev --no-turbofan`, `--sparkplug --always-sparkplug --no-maglev --no-turbofan`, `--no-turbofan`, default full V8)
- **Pinned Stress Suites**: Speedometer 3.1 (`1386415b`), MotionMark 1.3.2 (`0e740d50`), JetStream 2.2 (`332d8ee1`), Census2x (`5835edd58c1d`)

---

## 1. Architecture Summary

### Layer 1: Heap/Store Fast Paths & 4-Way Polymorphic Inline Caches
- **`sg-heap`**: Expanded `STARTS_CACHE_LEN` (`1024 -> 16384`), cached active nursery bounds `[active_start, active_end)` for lock-free `is_young` and JIT write-barrier checks, added `shape_raw`/`set_shape_raw` for rooted handles, and added single-validation fast helpers (`read_slot_if_shape`, `read_overflow_if_shape`, `read_proto_if_shape`, `write_slot_if_shape`, `write_overflow_if_shape`, `transition_inline_if_shape`, `read_dense_element`, `write_dense_element`, `lend_dense_elements`, `env_get_fast`, `env_set_fast`, `write_barrier_after_jit_store`).
- **`sg-store`**: Implemented `HeapStore::with_elements`, fast `env_get`/`env_set`, `shape_epoch` bump on shape sweeps, and `ic_get`/`ic_set`/`ic_plan_get`/`ic_plan_set`/`ic_get_elem`/`ic_set_elem`/`ic_plan_elem` in [`crates/sg-store/src/ic.rs`](../../../crates/sg-store/src/ic.rs). Retains `#![forbid(unsafe_code)]`.
- **`sg-vm`**: Added 4-way `PropIcSlot` and monomorphic `CallIc` per feedback slot, VM-wide `sync_all_ics()` invalidation whenever `shape_epoch` advances after a major-GC shape sweep, and `OriginState::enter_jit_frame` to preserve HTML script provenance (`unhandledrejection`, `window.onerror`, `Error.stack`) across JIT calls. Retains `#![forbid(unsafe_code)]`.

### Layer 2: W^X ARM64 Baseline + IC JIT (`crates/sg-jit`)
- **W^X Memory Safety**: Executable memory is isolated in [`crates/sg-jit/src/mem.rs`](../../../crates/sg-jit/src/mem.rs) using macOS `MAP_JIT` + RAII `WriteGuard` (`pthread_jit_write_protect_np`) + `sys_icache_invalidate`. Pages are never mapped RWX.
- **Kill Switch**: `HIWAVE_JS_JIT=0` disables JIT compilation globally and falls back cleanly to the Layer 1 IC interpreter.
- **Tier-Up & OSR**: Functions tier up at `JIT_TIER_THRESHOLD = 8` calls/back-edges, supporting both entry (`pc = 0`) and on-stack replacement (OSR) at loop headers.
- **Inline Codegen**:
  - NaN-boxed `int32` / `f64` arithmetic (`+`, `-`, `*`, `/`, `%`, `Inc`, `Dec`, `Neg`), `FCVTZS`/`UCVTF` bitwise & unsigned-right-shift (`>>>`) ops, and fused compare-and-branch ops.
  - 4-way polymorphic `GetProp` / `SetProp` (own inline, overflow, `Array.length`, up to 2-hop prototype data reads, and inline shape transitions with inline generational write-barrier check).
  - Dense `GetElem` / `SetElem` with hole check and write barrier.
  - Inline closure `LoadEnv` / `StoreEnv`.
  - Monomorphic direct JIT-to-JIT `CallIc` (including sloppy methods with object `this` and exact caller `exit_pc` propagation on callee throws).

---

## 2. Standalone JS Engine Benchmarks (16 JetStream Workloads, `jsbench`, 4 Iterations, Steady Median ms)

Lower is better (`ms`). Geometric mean speedup over HiWave V1.8.0 baseline: **4.60×** (peak **16.93×**). Geometric mean gap vs V8 Ignition reduced from **~16.5×** to **3.58×**, beating V8 Ignition & Sparkplug on `crypto` and `navier-stokes` and beating V8 Sparkplug on `richards`.

| Workload | SG V1.8.0 (ms) | SG ARM64 JIT (ms) | Speedup | V8 Ignition (ms) | V8 Sparkplug (ms) | V8 Maglev (ms) | V8 Full (ms) | SG JIT / V8 Ign |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `crypto` | 407.88 | **24.09** | **16.93×** | 72.23 | 117.47 | 3.92 | 1.96 | **0.33×** |
| `navier-stokes` | 426.65 | **27.02** | **15.79×** | 55.96 | 66.61 | 4.99 | 3.64 | **0.48×** |
| `richards` | 1,526.54 | **109.73** | **13.91×** | 96.54 | 129.61 | 4.37 | 2.56 | 1.14× |
| `ai-astar` | 2,804.43 | **245.38** | **11.43×** | 84.75 | 86.05 | 10.19 | 11.11 | 2.90× |
| `delta-blue` | 1,109.07 | **155.40** | **7.14×** | 77.78 | 83.03 | 2.07 | 1.76 | 2.00× |
| `Babylon` | 629.16 | **109.30** | **5.76×** | 25.02 | 24.26 | 2.54 | 2.39 | 4.37× |
| `cdjs` | 2,119.51 | **402.09** | **5.27×** | 148.78 | 178.72 | 19.24 | 15.55 | 2.70× |
| `stanford-crypto-sha256` | 681.44 | **154.56** | **4.41×** | 103.24 | 129.66 | 7.74 | 3.49 | 1.50× |
| `hash-map` | 2,313.08 | **557.51** | **4.15×** | 186.72 | 266.37 | 15.32 | 8.20 | 2.99× |
| `UniPoker` | 2,519.66 | **723.89** | **3.48×** | 67.47 | 43.06 | 12.99 | 12.02 | 10.73× |
| `earley-boyer` | 694.67 | **220.00** | **3.16×** | 36.61 | 42.00 | 4.90 | 4.29 | 6.01× |
| `Basic` | 395.39 | **173.63** | **2.28×** | 22.14 | 24.58 | 3.72 | 3.33 | 7.84× |
| `OfflineAssembler` | 5,739.02 | **2,672.16** | **2.15×** | 146.19 | 106.33 | 20.66 | 19.73 | 18.28× |
| `raytrace` | 1,555.29 | **827.55** | **1.88×** | 61.49 | 61.46 | 4.96 | 2.99 | 13.46× |
| `splay` | 618.60 | **370.59** | **1.67×** | 41.84 | 42.35 | 8.46 | 7.67 | 8.86× |
| `Air` | 296.35 | **212.79** | **1.39×** | 17.90 | 15.69 | 5.02 | 4.76 | 11.89× |
| **Geomean (16 workloads)** | — | — | **4.60×** | — | — | — | — | **3.58×** |

### Kill-Switch Verification (`HIWAVE_JS_JIT=0` vs Default)
- `richards`: `HIWAVE_JS_JIT=0` = 354.5 ms (Layer 1 IC interpreter) vs JIT enabled = 133.8 ms
- `navier-stokes`: `HIWAVE_JS_JIT=0` = 146.4 ms (Layer 1 IC interpreter) vs JIT enabled = 35.2 ms

---

## 3. Full Browser Stress Suites (HiWave Headless vs Pinned Chrome 148)

All runs executed via `tools/stress/run.py` offline (`load_valid = true`, `errors = 0`, `engine_errors = 0`).

### Headline Summary

| Suite | Chrome 148 (`cft148`) | HiWave V1.8.0 Baseline | HiWave + SG ARM64 JIT | Delta (JIT vs V1.8.0) |
| --- | ---: | ---: | ---: | ---: |
| **Census2x** (`--quick`, 12/12 pages ok, scored vs Chrome 148) | ref (40.7s) | 14.69 (92.4s) | **20.16** (64.2s) | **+37.2%** |
| **Speedometer 3.1** (19 working subtests, 3 iters)\* | 42.34 (full 20/20, 10 iters) | 0.198 (591.2s) | **0.281** (516.1s) | **+42.1%** (+55.8% iter 1) |
| **MotionMark 1.3.2** (full 8 subtests) | 7,673.61 (324.5s) | hung on `Multiply` (30s watchdog) | **312.69** (391.0s) | **unblocked (8/8 ok)** |
| **JetStream 2.2** (in-browser)\*\* | 436.34 (49.5s) | — | stalls on nested `magicframe`/watchdog | see Section 2 (`jsbench`) |

\* `Perf-Dashboard` (the 20th Speedometer 3.1 subtest) stalls identically on untouched V1.8.0 baseline, with `HIWAVE_JS_JIT=0`, and with JIT enabled (pre-existing DOM/fetch stall tracked as a separate follow-up).
\*\* In-browser JetStream 2.2 exceeds the 30s single-turn watchdog on `UniPoker` and stalls advancing between nested `magicframe` tests.

### Speedometer 3.1 Subtest Breakdown (ms, lower is better)

Every one of the 19 working subtests improved under the ARM64 JIT:

| Subtest | Chrome 148 (ms) | HiWave V1.8.0 (ms) | HiWave SG JIT (ms) | Speedup |
| --- | ---: | ---: | ---: | ---: |
| `Charts-observable-plot` | 33.5 | 1,927.2 | **812.5** | **2.37×** |
| `Charts-chartjs` | 30.5 | 2,048.4 | **877.3** | **2.33×** |
| `React-Stockcharts-SVG` | 55.6 | 4,221.1 | **2,511.0** | **1.68×** |
| `TodoMVC-jQuery` | 72.1 | 9,271.8 | **6,838.0** | **1.36×** |
| `TodoMVC-React-Redux` | 23.5 | 8,285.0 | **6,347.4** | **1.31×** |
| `Editor-TipTap` | 48.9 | 1,217.6 | **978.4** | **1.24×** |
| `TodoMVC-React-Complex-DOM` | 22.9 | 9,810.2 | **8,107.6** | **1.21×** |
| `TodoMVC-Angular-Complex-DOM` | 19.7 | 11,038.0 | **9,486.0** | **1.16×** |
| `TodoMVC-Backbone` | 17.1 | 4,166.0 | **3,587.6** | **1.16×** |
| `TodoMVC-JavaScript-ES5` | 30.2 | 6,568.3 | **5,748.0** | **1.14×** |
| `Editor-CodeMirror` | 16.6 | 1,097.2 | **965.5** | **1.14×** |
| `TodoMVC-Vue` | 14.6 | 9,097.6 | **8,095.4** | **1.12×** |
| `TodoMVC-JavaScript-ES6-Webpack-Complex-DOM` | 28.7 | 7,618.0 | **6,871.3** | **1.11×** |
| `NewsSite-Nuxt` | 41.1 | 32,382.6 | **29,261.3** | **1.11×** |
| `NewsSite-Next` | 49.3 | 27,108.1 | **25,022.0** | **1.08×** |
| `TodoMVC-WebComponents` | 10.4 | 7,401.4 | **6,888.1** | **1.07×** |
| `TodoMVC-Lit-Complex-DOM` | 10.9 | 15,518.1 | **14,597.0** | **1.06×** |
| `TodoMVC-Preact-Complex-DOM` | 8.2 | 9,245.6 | **8,800.3** | **1.05×** |
| `TodoMVC-Svelte-Complex-DOM` | 7.9 | 10,024.5 | **9,584.1** | **1.05×** |

### MotionMark 1.3.2 Subtest Breakdown (score, higher is better)

| Subtest | Chrome 148 | HiWave SG JIT |
| --- | ---: | ---: |
| `Paths` | 75,174.20 | **2,510.16** |
| `Canvas Lines` | 70,677.29 | **1,816.48** |
| `Canvas Arcs` | 30,398.96 | **1,301.34** |
| `Leaves` | 4,991.98 | **441.08** |
| `Suits` | 4,237.18 | **398.77** |
| `Design` | 820.58 | **72.36** |
| `Multiply` | 5,947.83 | **43.70** |
| `Images` | 721.04 | **27.70** |
| **Overall Score** | **7,673.61** | **312.69** |

---

## 4. Verification Summary

- `cargo test -p sg-jit`: **3/3 passed** (live ARM64 CPU execution tests)
- `cargo test -p sg-store --test jit_differential`: **4/4 passed** (interpreter vs JIT differential tests including GC stress = 31 and major-GC shape-sweep IC invalidation regression)
- `cargo test -p sg-heap -p sg-store -p sg-vm`: **all passed**
- `cargo test -p rustkit-js --lib`: **121/121 passed**
- `cargo test -p rustkit-bindings --lib`: **1,065/1,065 passed** (after fixing JIT slow-path `ScriptOrigin` propagation for `unhandledrejection`)
- `cargo check -p rustkit-engine --features headless && cargo check -p hiwave-app`: **passed**
- `scripts/maint/file_sizes.py check develop`: **0 violations**

---

## 5. Addendum: Cross-Realm Async/Generator Resume Fix (`Perf-Dashboard` & JetStream 2.2)

### Root Cause
`resume_async` (`crates/sg-vm/src/async_fn.rs`), `async_gen_step` (`crates/sg-vm/src/async_gen.rs`), and `generator::resume` (`crates/sg-vm/src/generator.rs`) discarded the function's `realm` from `Callable::Script { code, .. }` instead of entering `RealmGuard::enter(store, u32::from(realm))`. Because microtasks drain under `RealmId::MAIN`, any `async`/`await` or generator executing inside an `<iframe>` resumed in the parent realm instead of its own iframe realm. In Speedometer 3.1 `Perf-Dashboard`, `await fetch('..' + url)` resumed in Speedometer's top-level realm and threw `ReferenceError: cachedJSONs is not defined`, rejecting `Promise.all` so `#app-is-ready` was never mounted.

### Post-Fix Verification (`develop` `41ffaeb24` + cross-realm async fix, M2 Max)

- **Speedometer 3.1 — Full 20/20 Subtests (`develop-sg-jit-full20`, 3 iterations, zero skips, `load_valid=true`, `0` errors, `0` engine errors):**
  - **Overall Score**: **`0.234`** (Geomean `5,755.8 ms`, wall `635.2s`)
  - **Per-iteration progression**: Iter 1 **`0.430`** (`2,327.5 ms`) → Iter 2 **`0.151`** (`6,627.5 ms`) → Iter 3 **`0.120`** (`8,312.6 ms`)
  - **`Perf-Dashboard`** (previously hanging): **`1,580.5 ms`** mean across 3 iterations (isolated 1-iter `1,549.0 ms`, `4.8s` wall) vs Chrome 148 **`29.77 ms`**
  - Note: Iter 1→3 exhibits a ~3.5× linear slowdown (`2.3s → 6.6s → 8.3s`) and monotonic RSS growth (~1.7 GB by iter 3) that also appeared in the pre-JIT V1.8.0 baseline (`3.0s → 6.5s → 9.4s`); tracked separately for iframe/heap teardown investigation.
- **In-Browser JetStream 2.2 (`sg-jit-js2-fast2`, `crypto` + `navier-stokes`, `load_valid=true`, `0` errors, `0` engine errors):**
  - **Combined Score**: **`141.70`** (`14.8s` wall) — `crypto` **`145.70`**, `navier-stokes` **`137.81`**
  - Confirms JetStream 2.2's nested `magic` → `magicframe` driver now advances and posts `/report` cleanly (heavier tests like `richards` at 21.4s still trip the default 15s `--script-budget-ms` watchdog).
- **Regression Tests**:
  - `cargo test -p sg-store --test cross_realm_async`: **1/1 passed** (`async`/`await`, `async function*`, and `function*` across child realms)
  - `cargo test -p sg-store --test jit_differential`: **4/4 passed**
  - `cargo test -p rustkit-js --lib`: **121/121 passed**

---

## 6. Addendum: `WeakMap` / `WeakSet` / `WeakRef` GC Reclamation Fix (Eliminates 3.5× Speedometer Cross-Iteration Slowdown)

### Root Cause
`sg-heap` clears collected weak cells and ephemerons to `W::EMPTY` (`Value::undefined()`, `Kind::Undefined`), whereas `crates/sg-store/src/weak.rs` only checked for `Kind::Hole` (`rehash_weak_table`, `weak_map_set_impl`, `weak_set_add_impl`, `weak_ref_deref_impl`). Consequently:
- Every GC-cleared `WeakMap`/`WeakSet` entry was treated as **live forever**, hashed to **bucket `0`** (`_ => 0`) on rehash, packed table slots `1..N` solid with dead ephemerons, and grew tables monotonically without shrinking.
- Every lookup in frame-tree-shared `WeakMap`/`WeakSet` tables (events, DOM nodes, Vue/React internals) linearly scanned tens of thousands of dead old-space ephemerons while calling `Heap::read_slot` → `OldSpace::is_start` → `BTreeMap::range` on every probe step (>80% of total CPU samples).

### Fix (`crates/sg-store/src/weak.rs`)
- Recognize both `Kind::Undefined` (GC-cleared `W::EMPTY`) and `Kind::Hole` (deleted) via `is_dead_weak_key`.
- Eliminate `Heap::read_slot` (`OldSpace::is_start` / `BTreeMap::range`) from all weak-table probe loops using `scope.load_into` + `scope.peek`.
- Use zero-allocation Knuth Algorithm R backward-shift deletion (`remove_weak_slot`) on `delete()`, trailing dead-slot pruning on `get()`/`has()`, tombstone compaction (`WEAK_REHASH_TOMBSTONES = 8`) on `set()`/`add()`, and capacity shrinking in `rehash_weak_table`.
- Added regression test `crates/sg-store/tests/weak_table_reclaim.rs`.

### Impact on Full 20/20 Speedometer 3.1 (3 iterations, zero skips, `load_valid=true`, 0 errors, M2 Max)

| Run | Score (↑) | Geomean (↓) | Iter 1 → 2 → 3 Score | Wall Time | Gap vs Chrome 148 (`42.34`) |
| --- | ---: | ---: | --- | ---: | ---: |
| V1.8.0 baseline (19/20) | 0.198 | 6,281 ms | `0.333 → 0.155 → 0.107` | 591.2s | 213.7× |
| `develop` + SG JIT + async fix (20/20) | 0.234 | 5,756 ms | `0.430 → 0.151 → 0.120` | 635.2s | 181.2× |
| **+ Weak-table GC reclamation fix (20/20)** | **0.738** | **1,364 ms** | **`0.694 → 0.697 → 0.824`** | **122.4s** | **57.4×** (Iter 3: **51.4×**) |

- **3.16× higher full 20/20 Speedometer 3.1 score** (`0.234 → 0.738`), **5.19× faster wall time** (`635.2s → 122.4s`), **3.74× over V1.8.0 baseline**, and **zero cross-iteration degradation** (Iter 3 is actually faster than Iter 1; isolated 5-iter `TodoMVC-Vue` went from `628.6 → 1,859.6 ms` to a flat `556.1 ± 9.1 ms`).

### Per-Subtest Speedometer 3.1 Breakdown (mean ms, ↓ lower is better)

| Subtest | Chrome 148 | Before Weak Fix (20/20) | **After Weak Fix (20/20)** | Speedup | Gap vs Chrome |
| --- | ---: | ---: | ---: | ---: | ---: |
| `TodoMVC-Vue` | 14.58 | 11,206.6 | **670.7** | **16.71×** | 46.0× |
| `TodoMVC-Preact-Complex-DOM` | 8.16 | 9,810.8 | **656.4** | **14.95×** | 80.4× |
| `TodoMVC-Lit-Complex-DOM` | 10.93 | 16,760.5 | **1,155.0** | **14.51×** | 105.7× |
| `TodoMVC-Svelte-Complex-DOM` | 7.88 | 10,080.6 | **740.1** | **13.62×** | 93.9× |
| `TodoMVC-Angular-Complex-DOM` | 19.68 | 16,225.1 | **1,311.2** | **12.37×** | 66.6× |
| `NewsSite-Next` | 49.29 | 30,961.7 | **3,215.2** | **9.63×** | 65.2× |
| `TodoMVC-WebComponents` | 10.44 | 6,869.1 | **720.1** | **9.54×** | 69.0× |
| `NewsSite-Nuxt` | 41.08 | 33,958.9 | **3,747.6** | **9.06×** | 91.2× |
| `TodoMVC-Backbone` | 17.08 | 5,129.2 | **603.2** | **8.50×** | 35.3× |
| `TodoMVC-ES6-Webpack-Complex-DOM` | 28.68 | 7,479.1 | **1,433.4** | **5.22×** | 50.0× |
| `TodoMVC-JavaScript-ES5` | 30.19 | 5,484.8 | **1,093.9** | **5.01×** | 36.2× |
| `TodoMVC-React-Complex-DOM` | 22.85 | 9,271.8 | **1,927.4** | **4.81×** | 84.4× |
| `TodoMVC-React-Redux` | 23.53 | 8,308.1 | **1,851.2** | **4.49×** | 78.7× |
| `TodoMVC-jQuery` | 72.10 | 8,750.3 | **3,513.7** | **2.49×** | 48.7× |
| `React-Stockcharts-SVG` | 55.62 | 3,175.9 | **2,342.3** | **1.36×** | 42.1× |
| `Charts-chartjs` | 30.47 | 1,695.2 | **1,511.5** | **1.12×** | 49.6× |
| `Perf-Dashboard` | 29.77 | 1,580.5 | **1,480.9** | **1.07×** | 49.7× |
| `Editor-TipTap` | 48.85 | 1,322.1 | **1,299.7** | **1.02×** | 26.6× |
| `Charts-observable-plot` | 33.51 | 1,524.8 | **1,577.6** | 0.97× | 47.1× |
| `Editor-CodeMirror` | 16.56 | 923.5 | **977.4** | 0.94× | 59.0× |
