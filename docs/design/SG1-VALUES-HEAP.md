# SG1: values and heap (design)

Status: draft for review. Items marked OPEN need a decision or a measurement before code. No benchmark
special-casing anywhere in this design.

## 1. Scope

SG1 owns: the Value type, the managed heap (nursery, old space, large objects), roots and handles, write barriers,
GC-stress mode, and the counters that gate all of it. SG2 (shapes, elements kinds, accessors) builds on the object
header and slot rules fixed here; SG3's interpreter and SG4's builtins call into the handle API fixed here.
`sg-heap` is the only crate that may contain `unsafe` for GC and layout; `sg-value` stays `forbid(unsafe_code)`.

## 2. Exits as deterministic counters

Wall-clock is report-only. Each exit becomes a counter pair, one from SG and one from V8 (d8 14.8.178), so a run is
comparable without timing.

| Exit | SG counter (per run, JSONL from sg-bench) | V8 side |
|---|---|---|
| Object literal alloc <= 2x Ignition | `allocs_per_literal`, `bytes_per_literal` (heap allocation count and bytes divided by literal evaluations, from a micro that evaluates one literal shape N times) | `--trace-gc-nvp`: `allocated` over the N-literal run, plus object count from `--trace-gc-object-stats` or a heap-size delta around a forced GC. OPEN: confirm the field names against d8 14.8 output; do not rely on memory |
| Splay / hash-map GC <= 2x Ignition | per collection: `bytes_traced`, `bytes_copied`, `bytes_promoted`, `bytes_swept`; per run: `collections_young`, `collections_old` | `--trace-gc-nvp` lines: `gc=` kind, `promoted`, `semi_space_copied`, `total_size_before/after`. OPEN: map each to ours; pick the subset both sides report |
| GC-stress / Miri / ASan clean | pass/fail, no counter | n/a |

Rules: (a) a counter compares only against a V8 figure of the same kind; (b) pointer compression affects V8's bytes
(Chrome uses it, a stock d8 build may not): OPEN, check `d8 --version` build flags and compare allocation COUNT first,
bytes second; (c) SG's bytes per literal is computed from the header + slot layout in section 4, so it is checkable
without running anything.

## 3. Value

64-bit NaN-boxed. A double is stored as itself; every NaN produced by arithmetic is canonicalized to one quiet NaN
before it can be stored, so no double collides with a tagged pattern. The tagged space is the negative quiet-NaN
range; a tag in the high bits and a 48-bit payload below.

Tags: `int32` (own tag: integer fast paths and, in SG2, elements kinds depend on it), `undefined`, `null`, `bool`,
and heap pointers `string`, `symbol`, `bigint`, `object`. An `int32` result that overflows becomes a double (same
observable semantics as the number type; the int32 tag is a representation, never visible).

Properties: Value is `Copy`, 8 bytes, has no lifetime. A Value holding a heap pointer is NOT safe to keep across
anything that can allocate (the object may move). That rule is what the handle model in section 5 exists to enforce
in the type system. Immediates (undefined, null, bool, int32, double) need no rooting.

Pointers: macOS arm64 user addresses fit in 48 bits; pointer authentication does not sign data pointers in our
allocator. OPEN: confirm on aftermath that no allocation lands above 2^47.

## 4. Heap

- Object header: one word. Holds the object's kind/layout id, GC mark bit, forwarding bit, and age. SG2 adds its
  shape pointer as a second header word (reserved now so objects do not change size later). Object literal bytes =
  header (8) + shape word (8, SG2) + inline slots (8 each). That is the number section 2 gates on.
- Nursery: two semispaces, bump allocation (a pointer compare and add on the fast path), default 1 MB each,
  configurable by flag and by the stress harness. Scavenge is a Cheney copy: roots plus the remembered set
  (section 6), copy live objects to the other semispace; an object that survives two scavenges is promoted.
- Old space: page-based (256 KB pages), allocated by promotion and by direct pretenuring of large or known
  long-lived allocations. Stop-the-world mark-sweep first; compaction evacuates the most fragmented pages
  (forwarding words in the old copy). Incremental or concurrent marking is NOT in SG1 (OPEN: decide after counters
  show pause shape).
- Large object space: objects over a threshold (OPEN: start at 64 KB) get their own mapping and never move.
- Weak things: weak references, ephemerons (WeakMap), finalization callbacks get a weak-slot kind and a post-mark
  processing pass in the design now, implemented when SG4 needs them.
- Strings: a heap kind with flat storage in SG1; ropes/cons strings are an SG4 decision (OPEN, they change the
  literal and concat counters).

## 5. Roots and handles (the part SG3, SG4 and bindings all touch)

Moving GC means a Rust reference or raw Value held across an allocation dangles. The model:

- `Heap` owns a handle stack: an arena of root slots the collector scans and updates.
- `Scope<'s>` is a guard that marks a position on the handle stack and pops to it on drop. `Local<'s>` is a Copy
  handle borrowed from a scope: an index to a slot, not the Value. Reading goes through `local.get(&scope) -> Value`
  (a copy). No API hands out `&` or `&mut` into heap memory across a call that can allocate; object access is by
  closures or copied fields (`with_object(local, |o| ..)`) in which allocation is impossible by construction.
- `EscapableScope`: before opening a child scope the parent reserves one slot; `escape(local)` writes the child's
  result into that slot and returns a `Local<'parent>`. This is how a value returned from a call survives the child
  frame popping. A call API therefore has the shape
  `ctx.call(callee, this, args) -> Result<Local<'a>, Exception>` where `'a` is the caller's scope.
- `Global<T>` (persistent handle): a slot in a separate root table for values that outlive any scope (module
  records, the realm intrinsics, the identity map of section 7). Freed explicitly or by RAII.
- Exceptions: a thrown value lives in a rooted `pending_exception` slot of the realm; `Err(Exception)` is a unit
  marker, never a Value payload, so no unrooted Value travels in a `Result`.
- Borrows: one `CallCtx<'s> { realm, scope }` is passed to natives and to re-entry, so there are not two `&mut`
  parameters plus a callback. `Heap` mutation uses interior mutability inside `sg-heap` (the only unsafe crate);
  the public API takes `&Heap`.

Native function ABI needs (from the SG4 builtins work), all expressed in these types:
`fn(ctx: &CallCtx, this: Local, args: Args, callee: Local, new_target: Option<Local>) -> Result<Local, Exception>`.
`Args` is the real argument slice, unpadded, with `get(i)` returning undefined past the end and `len()`; arity
metadata sits on the function descriptor, not in the call. `callee` and `new_target` are rooted by the caller's
frame for the duration of the call (a bound function, a Promise resolver, a Proxy revoker read captured state
through `callee`).

## 6. Write barriers and the remembered set

Generational: an old-to-young pointer store must be recorded. Barrier = after storing a heap pointer into an object
field, if the holder is in old space and the stored object is in the nursery, push the slot address into the
remembered set (deduplicated by a per-page card byte; OPEN: card table vs. slot buffer, measure with the counters).
Rules: every store of a Value into a heap object goes through one `Heap::store` entry (so there is one place to
audit); the interpreter and later tiers call it, never write fields raw. Stores of immediates skip the barrier.
Compaction updates remembered slots.

## 7. Bindings boundary

Today `JsValue::Object` has no identity and DOM data rides `Box<dyn Any>`. SG needs:
- `ObjectId`-free identity: DOM node <-> JS wrapper is a weak identity map (node id to wrapper) so the same node
  yields the same JS object; the wrapper holds the node alive through a host-data slot with a finalizer.
- Cross-heap edges: the DOM keeps JS values (event listeners, callbacks), and wrappers keep DOM nodes: cycles
  through both worlds. The heap exposes an embedder tracing hook (a visitor the DOM implements) so the collector
  sees edges from DOM to JS and can collect a cycle. OPEN: whether DOM-held JS values are `Global`s (leaks cycles)
  or traced edges (needs the hook). Recommendation: traced edges, it is the only version that does not leak.
- The binding functions use the same `CallCtx`/`Local` types as natives; no separate value type.

## 8. GC-stress, Miri, ASan

`GC_STRESS=N` collects every Nth allocation (N=1 at every allocation). It runs in the sg-heap test suite and the
sg-diff fast corpus. A handle-model bug (an unrooted Value across an allocation) shows up as a wrong result or a
poisoned from-space read; from-space is filled with a poison pattern after each scavenge in stress builds so a stale
read fails loudly. Miri runs the sg-heap unit tests (no JIT, no mmap tricks in the test configuration; pages come
from the global allocator under Miri). ASan: the lane build with `-Zsanitizer=address` where the toolchain allows;
OPEN: pinned toolchain is stable, so ASan may need a nightly lane.

## 9. What drives SG1 code before SG3's interpreter exists

An allocation-mutator harness in `sg-heap` tests: small Rust "mutators" written against the section 5 API that
reproduce the allocation behaviour of the exit workloads without a JS engine: (a) object-literal churn (alloc N
literals of K slots, keep a window alive), (b) a splay-like tree insert/lookup/remove loop, (c) a hash-map insert/
delete loop with growth. Each prints the section 2 counters as JSON. The matching JS (same operations) runs in d8
with `--trace-gc-nvp` and the numbers are compared per operation. When SG3 lands, the same JS runs in SG and the
harness becomes the cross-check that the interpreter allocates what the mutator model said it would.

## 10. Engine trait to a leaf crate

`sg-engine` (Cargo.toml:10) depends on `rustkit-js`, which pulls Boa into anything that only wants the trait. Plan:
new crate `sg-engine-api` holding `Engine`, `Outcome`, `End` and the contract text, with an empty dependency list;
`sg-engine` keeps `BoaEngine` and the shell and depends on the api crate, re-exporting the names so users do not
change. Red test first: a script test over `cargo metadata` asserting `sg-engine-api` has no dependencies at all; it
fails on develop (the crate does not exist) and then on any later regression. Runs in the script-guards stage.

## 11. Open questions (need a decision or data)

1. Pointer compression comparison basis (section 2b). 2. Large-object threshold (64 KB start). 3. Card table vs slot
buffer. 4. Incremental marking in SG1 or later. 5. Ropes in SG1 or SG4. 6. DOM-to-JS edges: traced vs Global
(recommend traced). 7. ASan toolchain lane. 8. Exact V8 field names (section 2) from a real d8 14.8 run: the
SG0 re-baseline will have those lines, so read them there instead of guessing.
