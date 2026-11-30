# HiWave patches to boa_gc 0.22.0

`third_party/boa_gc` is the crates.io release of `boa_gc` 0.22.0 (upstream `boa-dev/boa` at
`337a3668`, the same release as the vendored `boa_engine`, `boa_parser` and `boa_ast`), wired in
through `[patch.crates-io]` in the workspace `Cargo.toml`. The first commit vendoring it is the
published crate unmodified (`diff -r` against the extracted `boa_gc-0.22.0.crate` differs only by
cargo's `.cargo-ok` marker, removed in the next commit; the `.crate` file's SHA-256 is the checksum
Cargo.lock recorded, `af82119558ab1002…`), so the patches below read as a diff against it. Each changed line is
marked `HIWAVE PATCH (<name>)`.

## Patch: a `Gc` drop reads no thread-local outside a sweep (`gc-drop-tls`)

**Why.** Every `Gc<T>` drop (every object, string or symbol value dropped, and the code block,
environment, realm and runnable a call frame clones and drops) calls `finalizer_safe()` before
decrementing the count, and `finalizer_safe()` read the thread-local `GC_DROPPING`. On macOS a
thread-local access is a function call (`_tlv_get_addr`). The Mac profile of JetStream
(`docs/diagnostics/2026-11-29/regex1_mac_profile.md`) puts value drops at 12-16% of samples and
thread-local access at 5-6%, ~40% of it from the drop path on richards.

**What (Apple targets only).** `src/lib.rs`: a process-wide `SWEEPING_THREADS: AtomicUsize`.
`DropGuard::new` raises it before setting the thread's `GC_DROPPING`, and `DropGuard::drop` lowers
it after clearing the flag. `finalizer_safe()` returns `true` at once when the count is 0 (a relaxed
load, no thread-local) and reads the thread's flag otherwise. A sweeping thread always sees its own
raise (program order), so it falls back to its flag and gets `false` as before. Another thread may
read the count stale in either direction, but its own flag is `false`, so its answer is `true`
either way. All of it is under `#[cfg(target_vendor = "apple")]`; elsewhere the code is upstream's.

**Why Apple only.** On Windows (release `jsbench`, JetStream workloads, develop 455de1e4, three
interleaved rounds) the same change on every target measured **+3.0%** (16-workload geomean, 13 of 16
slower), and with the fallback moved out of line (`#[cold]`, `#[inline(never)]`) **+16%** on seven
workloads. The vendored crate unmodified measured +1.2% (seven workloads, within noise). The slow
path was not the cause: richards reached it 87,795 times in three iterations, all inside sweeps, and
the count was 0 at the end. The likely reason (not verified) is that a thread-local read on Windows
and Linux is a few inline instructions the compiler can hoist and merge, which it does not do for an
atomic load; on macOS the read is an opaque call either way. Only a Mac measurement can say whether
the change pays there.

**Tests.** `src/test/drop_guard.rs`: a value dropped by the sweep sees `false`, and the thread sees
`true` before and after; a second thread asked while the first is inside its sweep sees `true`; an
unreachable two-node cycle freed by one sweep drops each node's `Gc` to the other without touching
it (both drops see `false`, the heap ends empty); a finalizer that drops its `Gc` field during
collection sees `true` (finalizers run before the sweep frees anything) and the heap ends empty. On
Apple targets they exercise the count; elsewhere they pin the upstream behaviour. With the count's
answer forced to `true`, both fail. Every boa_gc test passes on Windows
(`cargo test --manifest-path third_party/boa_gc/Cargo.toml`: 34 passed), and the crate and its tests
compile for `aarch64-apple-darwin` (`cargo check --target aarch64-apple-darwin --tests`) with no
warnings.
