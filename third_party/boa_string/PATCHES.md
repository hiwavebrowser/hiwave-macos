# Vendored boa_string 0.22.0, with HiWave's patches

Source: crates.io `boa_string` 0.22.0 (upstream `boa-dev/boa` at `337a3668`, `core/string`), the
version `Cargo.lock` pins and the vendored Boa depends on. The first commit that added this directory
is the crate exactly as published; every change since is marked `HIWAVE PATCH (...)` and described
here. Wired in through `[patch.crates-io]` in the workspace `Cargo.toml` and excluded from the
workspace, like the vendored Boa. Licence as upstream (Unlicense OR MIT, see `Cargo.toml`).

Its own tests: `cargo test --manifest-path third_party/boa_string/Cargo.toml`, and
`cargo +nightly miri test --manifest-path third_party/boa_string/Cargo.toml` for the unsafe code.

## Patch: a slice of a slice holds the original string (`slice-chain`)

**Why.** One owner for the text, however many times it is cut: less memory held per slice.

**What.** `SliceString::new`: cutting from a slice holds what that slice holds. By induction a slice
never holds a slice.

**Tests.** `crates/rustkit-js/tests/slice_chain.rs` (a string cut many times) and
`a_slice_of_a_slice_holds_the_original` in `src/tests.rs`.

## Patch: digits have no sign of their own (`digits-without-sign`)

**Why.** `Number("0x+1")` was 1 and `Number("-inf")` was -Infinity; both are NaN.

**What.** `JsStr::to_number` refuses a `+` after `0x`, `0o` and `0b`, and an `i` after a sign. Marked
`HIWAVE PATCH (digits-without-sign)`; the whole of it is in `third_party/boa_engine/patches/digits-without-sign.md`.

**Tests.** `crates/rustkit-js/tests/digits_without_sign.rs`.
