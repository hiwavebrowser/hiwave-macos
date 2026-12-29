# Vendored boa_ast 0.22.0, with HiWave's patches

Source: crates.io `boa_ast` 0.22.0 (upstream `boa-dev/boa` at `337a3668`, `core/ast`),
the version `Cargo.lock` pins and `boa_parser` / `sg-bytecode` depend on.
Wired in through `[patch.crates-io]` in the workspace `Cargo.toml`. Licence as upstream
(`Unlicense OR MIT`, see `Cargo.toml`).

Its own unit tests: `cargo test --locked -p boa_ast --lib`.

## Patch: AST-owned UTF-16 binding names (`ast-name-utf16`)

**Why.** After removing the Boa runtime (`boa_engine`) and GC (`boa_gc`), `boa_ast` was the
sole remaining reverse dependency of `boa_string`, used only to store and look up binding
names in `scope.rs` and `scope_analyzer.rs`.

**What.** `Cargo.toml` drops `boa_string`; `src/name.rs` introduces `AstName(Rc<[u16]>)`, a
shared immutable UTF-16 code-unit slice wrapper that preserves unpaired surrogates verbatim
without lossy UTF-8 conversion, compares and hashes by UTF-16 content across interners,
clones in O(1) without allocation, and implements `Borrow<[u16]>` so `Scope` lookup methods
accept `&[u16]` with zero heap allocations. `src/lib.rs` replaces `ToJsString` with
`ToAstName`, and `src/scope.rs` / `src/scope_analyzer.rs` migrate from `JsString` to
`AstName` and `&[u16]`. Marked `HIWAVE PATCH (ast-name-utf16)`.

## Other patches in this crate

Existing scope-analysis patches carried from the vendored AST are marked `HIWAVE PATCH (...)`
in `src/scope.rs` and `src/scope_analyzer.rs` (`scope-name-index`, `arrow this`,
`eval-var-per-call`, `eval-function-locals`, `switch-tdz`, `using-runtime`, `lazy-reparse`).
