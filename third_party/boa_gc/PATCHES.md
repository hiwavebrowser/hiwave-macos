# HiWave patches to boa_gc 0.22.0

`third_party/boa_gc` is the crates.io release of `boa_gc` 0.22.0 (upstream `boa-dev/boa` at
`337a3668`, the same release as the vendored `boa_engine`, `boa_parser` and `boa_ast`), wired in
through `[patch.crates-io]` in the workspace `Cargo.toml`. The first commit vendoring it is the
published crate unmodified, so the patches below read as a diff against it. Each changed line is
marked `HIWAVE PATCH (<name>)`.

## Patch: a `Gc` drop reads no thread-local outside a sweep (`gc-drop-tls`)

**Why.** Every `Gc<T>` drop (every object, string or symbol value dropped, and the code block,
environment, realm and runnable a call frame clones and drops) calls `finalizer_safe()` before
decrementing the count, and `finalizer_safe()` read the thread-local `GC_DROPPING`. On macOS a
thread-local access is a function call (`_tlv_get_addr`). The Mac profile of JetStream
(`docs/diagnostics/2026-11-29/regex1_mac_profile.md`) puts value drops at 12-16% of samples and
thread-local access at 5-6%, ~40% of it from the drop path on richards.

**What.** `src/lib.rs`: a process-wide `SWEEPING_THREADS: AtomicUsize`. `DropGuard::new` raises it
before setting the thread's `GC_DROPPING`, and `DropGuard::drop` lowers it after clearing the flag.
`finalizer_safe()` returns `true` at once when the count is 0 (a relaxed load, no thread-local) and
reads the thread's flag otherwise. A sweeping thread always sees its own raise (program order), so
it falls back to its flag and gets `false` as before. Another thread may read the count stale in
either direction, but its own flag is `false`, so its answer is `true` either way.

**Tests.** `src/test/drop_guard.rs`: a value dropped by the sweep sees `false`, and the thread sees
`true` before and after; a second thread asked while the first is inside its sweep sees `true`. A
`finalizer_safe()` that always answers `true` fails both. Every boa_gc test passes
(`cargo test --manifest-path third_party/boa_gc/Cargo.toml`: 32 passed).
