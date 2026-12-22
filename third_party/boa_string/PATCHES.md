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

## Patch: the bytes that joining strings copies are counted (`concat-work`)

**Why.** Whether building a string is linear is a count of bytes, not a time.

**What.** `src/work.rs`: `concat_work()`, this thread's joins, the bytes they wrote, and for results of
256 code units or more the bytes of the longest piece, which an appending loop copies again each time.
Off until `count_concat_work()`; while off, a join pays one relaxed load. The engine turns it
on with its work counters (`RUSTKIT_WORK_COUNTERS=1`), adds a line to the vm-stats report, and
`rustkit_js::string_join_bytes()` reads it.

**Tests.** `a_join_counts_the_bytes_it_writes` in `src/tests.rs`.

## Patch: adding to a long string copies the piece, not the string (`append-buffer`)

**Why.** Every `s += c` copied all of `s`, so building a string in a loop took time in the square of its
length.

**What.** `JsString::concat_strings` (used by `+`, `+=`, template literals and
`String.prototype.concat`) joins whole strings rather than borrowed text. A result under 256 code units
is made as before. From there, when the added pieces are small beside the longest one, the result is a
`GrowableString`: a range of a shared buffer with room at its ends (`src/vtable/growable.rs`). A later
join that adds at an end the string still reaches writes only the new pieces and returns a longer range;
the shorter string keeps its own. Two strings that extend the same one: the first takes the room, the
second copies. A full buffer is replaced by one half as long again (an eighth the first time, since most
long joins are never extended), so the copies add up to a few times the final length, at either end and
at both. Pieces of a quarter or more are joined by an exact copy, which that growth pays for.

Not a rope: every string is always flat. Reads, slices, equality, hashing, property keys and `JsStr`
borrows are what they were, there is nothing to flatten and no depth to recurse into. A buffer is at most
twice as long as any string in it, so a kept string never holds more than its own length again. A Latin-1
buffer that meets a UTF-16 piece is copied once, widened. The maximum string length is checked by the
callers, before the join, as before.

What stays a copy per step: many results each made from the same long prefix, and inserting in the
middle.

**Tests.** `src/tests.rs`: byte budgets for each shape at a million steps, 20,000 random joins against a
model with many strings alive and borrows held across joins (shorter under Miri), and the bound on what a
buffer holds. `crates/rustkit-js/tests/string_building.rs`: byte budgets for thirteen loops in JavaScript.

## Patch: a sequence's text is read through the allocation's pointer (`sequence-provenance`)

**Why.** Miri's default borrow model rejects reading the text through a pointer made from a reference
to the header, so the crate's tests could not run under it.

**What.** `seq_as_str` makes the pointer from the string's own pointer. The address is the same.

**Tests.** The crate's tests under Miri.
