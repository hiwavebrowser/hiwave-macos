# Vendored boa_gc 0.22.0, with HiWave's patches

Source: crates.io `boa_gc` 0.22.0 (upstream `boa-dev/boa`, `core/gc`), the version `Cargo.lock`
pins and the vendored Boa depends on. The first commit that added this directory is the crate
exactly as published (byte-identical to the registry's `boa_gc-0.22.0`, plus cargo's `.cargo-ok`
extraction marker, since removed); every change since is
marked `HIWAVE PATCH (...)` and described here. Wired in through `[patch.crates-io]` in the
workspace `Cargo.toml` and excluded from the workspace, like the vendored Boa. Licence as upstream
(Unlicense OR MIT, see `Cargo.toml`).

## Patch: a process-wide collection epoch (`gc-epoch`)

**Why.** IC-MONO-V2: the inline cache's one-compare check for a site's first shape must know the
shape it recorded is still alive without touching it. #1532 held the shape strongly (which kept
dead realms alive); #1544 held it weakly and checked the weak on every hit, a dependent load that
cost the whole gain on the Mac. boa_gc frees nothing outside a collection's sweep (and the
thread's `dump`), so "no collection since I recorded it" is enough. boa_gc already counts
collections, but in its thread-local state: reading that on every hit is a thread-local access, a
function call on macOS.

**What.** `src/lib.rs`: `static GC_EPOCH: AtomicU64`, bumped (Relaxed) at the start of every
`Collector::collect` and in `dump`, read with `pub fn gc_epoch()` (`#[inline]`, a Relaxed load: a
plain load on x86-64 and aarch64). A collection on any thread bumps it, which only makes readers
re-check more often. Marked `HIWAVE PATCH (gc-epoch)`.

**Tests.** `crates/rustkit-js/tests/gc_epoch.rs`: dropping the last handle neither frees the value
nor moves the epoch; `force_collect` advances the epoch and frees it. (boa_gc's own suite needs
dev-dependencies that are not in every seat's offline cache; the rustkit-js test runs everywhere.)
