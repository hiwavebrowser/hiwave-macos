# Vendored regress 0.12.0, with HiWave's patches

Source: crates.io `regress` 0.12.0 (upstream `ridiculousfish/regress`), the version `Cargo.lock`
pins and Boa 0.22 depends on. The first commit that added this directory is the crate exactly as
published (without its `.github` directory); every change since is marked `HIWAVE PATCH (...)` and
listed here. Wired in through `[patch.crates-io]` in the workspace `Cargo.toml`, and excluded from
the workspace like the vendored Boa. Licence as upstream (MIT OR Apache-2.0, `LICENSE-MIT`,
`LICENSE-APACHE`).

## Patch: the start-anchored shortcut with the `utf16` feature (`regex-anchored`)

**Why.** regress computes a start predicate for every regex; `StartAnchored` (the regex begins
with `^` in every alternative and has no `m` flag) means it can only match at the start, so the
executor tries one position. With the `utf16` feature, which Boa enables, `next_match` skipped
every predicate (they search bytes, which UTF-16 input has none of) and tried every position, the
anchored one included. A failing `/^x/` against a long string therefore cost a scan of the whole
string: ~3.2 ms per million characters on an M-series Mac. JetStream's OfflineAssembler lexes by
matching `^`-patterns against the rest of a large source string, ~400k matches per iteration, and
spent ~95% of its time there (`sample`, 2026-11-29).

**What.** `src/classicalbacktrack.rs`: under `utf16`, `next_match` sends `StartAnchored` to
`next_match_anchored` (no longer `cfg(not(feature = "utf16"))`; it searches no bytes) and every
other predicate to the plain search as before. Marked `HIWAVE PATCH (regex-anchored)`.

## Patch: one-position matching for sticky regexes (`regex-sticky`)

**Why.** regress has no sticky mode, so Boa searched from `lastIndex` and rejected a match that
started later: a failing sticky match was linear in the rest of the string, and
`RegExp.prototype[Symbol.split]` (whose splitter is sticky and is tried at every position) was
quadratic in the distance between separators.

**What.** `src/api.rs`: `Regex::find_at_utf16` and `Regex::find_at_ucs2` (`utf16` feature) return
the match that starts exactly at the given code-unit index, or None.
`src/classicalbacktrack.rs`: `BacktrackExecutor::match_at`, one `try_at_pos` at that position.
Lookbehind still sees the text before the position (the input is the whole string). Marked
`HIWAVE PATCH (regex-sticky)`.

**Tests.** The crate's own suites pass with and without `utf16` (`cargo test --release
[--features utf16]` in this directory; not run by the gate, the crate is excluded from the
workspace). The pins are in HiWave: `crates/rustkit-js/tests/regex_anchor_sticky.rs` (see
`third_party/boa_engine/PATCHES.md`, `regex-sticky`).

## Patch: a match counts its steps and can be ended (`regex-steps`)

**Why.** Backtracking can take longer than anyone waits (`/^(a+)+$/` against `aaa...!`), and the caller had no way to
end it.

**What.** `src/classicalbacktrack.rs`: `MatchAttempter` counts steps down and calls the caller's `poll` when 4,096 have
passed. A step is a backtrack (every failed start position is one) or a loop turn; 32 characters of a single-character
run or of a backreference are also one, whether or not the run reaches its minimum. No clock is read. When `poll` returns true every attempt fails at once and
`interrupted` is set, which a negative lookaround must not turn into a success. `src/api.rs`: `Regex::find_polled` is
`find_from_utf16`, `find_from_ucs2`, `find_at_utf16` or `find_at_ucs2` with a `poll`, and returns `Err(Interrupted)`
apart from "no match". The older entry points never poll. One single-character run is not cut short: it is linear in
the input. Marked `HIWAVE PATCH (regex-steps)`.

**Tests.** `crates/rustkit-js/tests/regex_steps.rs`.

## Patch: an escape's digits have no sign (`digits-without-sign`)

**Why.** `/\u+041/u` matched an `A`: `from_str_radix` takes a leading `+`. And when a high surrogate's escape was
followed by a `\u` that is no low surrogate, the pattern went on behind that `\u`: `/\uD83D\u0041/` looked for `0041`.

**What.** `src/parse.rs`: `hex_value` checks the digits; the position to go back to is taken before the `\u`; a wrong `\u` is an error with `v` too. Marked
`HIWAVE PATCH (digits-without-sign)`; the whole of it is in `third_party/boa_engine/patches/digits-without-sign.md`.

**Tests.** `crates/rustkit-js/tests/digits_without_sign.rs`.

## Patch: a pattern without `u` is code units (`code-units`)

**Why.** `/\uD83D\uDE00/` never matched the character it is written for: the two escapes were joined to one code point
though the text is matched by code units. And `/\u{2}/` matched U+0002 where it means two `u`.

**What.** `src/parse.rs`: `try_escape_unicode_sequence` joins a pair and reads `\u{...}` only with `u` or `v` and in a
group's name. Marked `HIWAVE PATCH (code-units)`.

**Tests.** `crates/rustkit-js/tests/digits_without_sign.rs`.
