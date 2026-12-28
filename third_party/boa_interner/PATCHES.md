# Vendored boa_interner 0.22.0, with HiWave's patches

Source: crates.io `boa_interner` 0.22.0 (upstream `boa-dev/boa` at `337a3668`, `core/interner`),
the version `Cargo.lock` pins and `boa_parser` / `boa_ast` / `sg-bytecode` depend on.
Wired in through `[patch.crates-io]` in the workspace `Cargo.toml` and excluded from the
workspace. Licence as upstream (`Unlicense OR MIT`, see `Cargo.toml`).

Its own tests: `cargo test --manifest-path third_party/boa_interner/Cargo.toml`.

## Patch: remove unused `boa_gc` dependency and GC traits (`no-boa-gc`)

**Why.** After removing the Boa runtime (`boa_engine`), `boa_interner` was the sole remaining
reverse dependency of `boa_gc`, solely for `#[derive(Finalize)]` and an empty `Trace`
implementation on the numeric `Sym(NonZeroUsize)` wrapper.

**What.** `Cargo.toml` drops `boa_gc`; `src/sym.rs` removes `use boa_gc::{Finalize, Trace, empty_trace}`,
the `Finalize` derive, and `unsafe impl Trace for Sym { empty_trace!(); }`. Marked
`HIWAVE PATCH (no-boa-gc)`. All other interner APIs and behaviour are unchanged.
