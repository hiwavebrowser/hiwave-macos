# MEM-SPEEDO: where Speedometer's memory goes (and REALM-LEAK-FIX)

Talos saw ~10.5 GB of RSS during a headless Speedometer run on Linux. Chrome runs the suite in
about 1 GB. This folder holds the first breakdown and the evidence behind REALM-LEAK-FIX.

## How it was measured

The measurement build was a diagnostic branch, `athena/mem-speedo`, never for merge. It is develop
5f42fa20 plus the following, all off unless `HIWAVE_MEM_DIAG` is set:
- a counting global allocator in `parity-capture`, giving the live Rust heap every 2 s;
- `boa_gc` heap figures: bytes in live `GcBox`es, live boxes, collections and the threshold;
- a weak probe per realm, counting realms made, dropped by the engine, and still reachable.
  `HIWAVE_MEM_DIAG=collect` runs a full collection before each sample.

Beside it:
- `mem_sampler.py` records the process's RSS and private bytes every 2 s (psutil);
- `mem_report.py` joins those samples with the per-step progress `tools/stress/run.py` reports,
  giving one row per workload.

Every run here is:

```
run.py --suite speedometer --engine hiwave-headless --iterations 1 --trace --keep \
    --env HIWAVE_NESTED_CONTEXTS=1 --env HIWAVE_MEM_DIAG=1
```

## Findings

**1. One iteration is ~1.2 GB of Rust heap on both platforms.**

The value at the end of Perf-Dashboard, the last workload:

| run | RSS | private | Rust heap | GcBox bytes | realms made / dropped / reachable |
|---|---|---|---|---|---|
| Windows, develop | 1,634 MB | 1,753 MB | 1,200 MB | 140 MB | 22 / 20 / 22 |
| Windows, develop + #1544, a collection before each sample | 1,609 MB | 1,730 MB | 1,192 MB | 127 MB | 22 / 20 / 22 |
| Linux (lane machine, Talos) | 1,556 MB | - | 1,212 MB | 151 MB | 22 / 20 / 22 |

Linux's `MALLOC_ARENA_MAX=2` left RSS and heap unchanged (1,547 MB and 1,217 MB): glibc's arenas
cost address space, not resident memory.

The ~10.5 GB was Speedometer's default ten iterations, not Linux. RSS was 8.5 GB at progress
event ~400 (t = 508 s), about 1.2 GB an iteration, and none of it came back.

**2. No dropped frame realm was ever collected.**

After every iteration, all 20 workload frames' realms were still reachable. That held after
70-85 collections, with or without #1544, and with a full collection forced before each sample.
Two independent roots held each one, and either alone was enough:

- **Boa (an upstream bug).** The root shape's prototype-transition cache was keyed by the
  prototype, held strongly. Every realm's intrinsics put their prototypes there, so a plain
  `boa_engine::Context` keeps every realm it ever made. A probe on bare Boa: a created and
  dropped realm stays reachable until the `Context` drops. Fix: `proto-transition-weak` in
  `third_party/boa_engine/PATCHES.md`.
- **Bindings.** Every realm put its `Event.prototype` in `SHARED.eventProtos`, the cross-realm
  table `isRealEvent` reads, and nothing removed it. Fix: `drop_child` calls
  `__rk.dropEventProto`.

Each probe level, with only the Boa root removed, and with both removed:

| probe | Boa root removed | both removed |
|---|---|---|
| rustkit-js: dropped realm | collected | collected |
| bindings: new_child, then drop_child | held | collected |
| engine: 5 iframes removed | 5/5 held | 0/5 held |

**3. On one iteration the leak does not set the peak.**

With both roots removed (Windows, the diagnostic switch for the Boa root), the heap dipped
mid-run: 168 MB against 426 MB after TodoMVC-Backbone. 13 of 20 dropped realms were still
reachable at the end, and the runner's hold on them is not traced yet. The single iteration
still ended at ~1.2 GB of heap: most of it is non-GC Rust heap that grows per workload.

The largest steps, Windows and Linux:

| workload | heap growth |
|---|---|
| TodoMVC-jQuery | +230-420 MB |
| TodoMVC-React-Complex-DOM | +130-160 MB |
| TodoMVC-ES6-Webpack | +110-140 MB |
| NewsSite-Nuxt | +73-141 MB |

Attributing that heap is the next step of MEM-SPEEDO. What REALM-LEAK-FIX should change is the
compounding across iterations; that needs a multi-iteration run, on a Linux lane machine and the Mac.

## Chrome

The two behaviours the fix must keep come from Chrome for Testing 148.0.7778.216, via
`tools/parity_oracle/frame_release_log.mjs`:

```
chrome 148.0.7778.216
event true:true
kept child,child,child,child,child
```

- **event:** an event constructed in a same-origin frame and dispatched in the parent, where a
  listener prevents it, is `defaultPrevented` and `dispatchEvent` returns `false`.
- **kept:** a removed frame's document that the page kept is still readable.
