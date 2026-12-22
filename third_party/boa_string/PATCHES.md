# Vendored boa_string 0.22.0, with HiWave's patches

Source: crates.io `boa_string` 0.22.0 (upstream `boa-dev/boa` at `337a3668`, `core/string`), the
version `Cargo.lock` pins and the vendored Boa depends on. The first commit that added this directory
is the crate exactly as published; every change since is marked `HIWAVE PATCH (...)` and described
here. Wired in through `[patch.crates-io]` in the workspace `Cargo.toml` and excluded from the
workspace, like the vendored Boa. Licence as upstream (Unlicense OR MIT, see `Cargo.toml`).

Its own tests: `cargo test --manifest-path third_party/boa_string/Cargo.toml`, and
`cargo +nightly miri test --manifest-path third_party/boa_string/Cargo.toml` for the unsafe code.

## Patch: a slice of a slice holds the original string (`slice-chain`)

**Why.** `s = s.slice(n)` in a loop, the shape of a tokenizer, made each string hold the one it was
cut from. The chain kept every step's header alive, and dropping its last string freed them one inside
the other: a long enough loop overflowed the native stack.

**What.** `SliceString::new`: cutting from a slice holds what that slice holds. By induction a slice
never holds a slice.

**Tests.** `crates/rustkit-js/tests/slice_chain.rs` (a million cuts, in a child process) and
`a_slice_of_a_slice_holds_the_original` in `src/tests.rs`.

## Patch: the bytes that joining strings copies are counted (`concat-work`)

**Why.** Whether building a string is linear is a count of bytes, not a time.

**What.** `src/work.rs`: `concat_work()`, this thread's joins, the bytes they wrote, and for results of
256 code units or more the bytes of the longest piece, which an appending loop copies again each time.
Off until `count_concat_work()`; while off, a join pays one relaxed load. The engine turns it
on with its work counters (`RUSTKIT_WORK_COUNTERS=1`), adds a line to the vm-stats report, and
`rustkit_js::string_join_bytes()` reads it.

**Tests.** `a_join_counts_the_bytes_it_writes` in `src/tests.rs`.
