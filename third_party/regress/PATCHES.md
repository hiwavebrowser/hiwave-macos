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

**What.** `Regex::find_in` and `Regex::find_polled` (below) take `sticky`: one `try_at_pos` at the given index.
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
`stopped` is set, which a negative lookaround must not turn into a success. `src/api.rs`: `Regex::find_in` and
`Regex::find_polled` take the `poll` and return `Err(Stopped::Interrupted)` apart from "no match". Upstream's entry
points never poll. One single-character run is not cut short: it is linear in
the input. Marked `HIWAVE PATCH (regex-steps)`.

**Tests.** `crates/rustkit-js/tests/regex_steps.rs`.

## Patch: a match remembers its way back in less memory, up to a limit (`regex-memory`)

**Why.** `/^(?:a|b)*$/` is an ordinary pattern, and a long text must neither fail before Chrome does nor take memory
without end. Upstream spends 120 bytes on each turn of that loop and allocates anew for every match and lookaround.

**What.** `src/position.rs`: an `IndexPosition` is four bytes (so is its `Option`), and a text has at most `MAX_LENGTH`
units. `src/classicalbacktrack.rs`: an entry is 16 bytes instead of 40; leaving a greedy loop and restoring its state
is one entry (`ExitGreedyLoop`); loop turns are counted in 32 bits (`src/types.rs`, `src/insn.rs`, `src/emit.rs`), and
`CompiledRegex::loops` holds where each loop begins. A turn of the loop above takes 32 bytes, one with a capture 64.
`Memory` is what a match works in, reused by the next; above 1 MiB it is given back. A match that needs more than its
limit ends with `Err(Stopped::OutOfMemory)`, which Boa throws as Chrome 148 does (`RangeError: Maximum call stack size
exceeded`). A lookaround uses a part of the same stack. `src/api.rs`: `Regex::find_in` with a `Memory` and
`Regex::find_polled`, which returns the match as one value; `find_at_utf16` and `find_at_ucs2`, which nothing uses now, are gone.

**Tests.** `crates/rustkit-js/tests/regex_memory.rs`, with small limits.

## Patch: a text of one-byte characters is read in place (`regex-one-byte`)

**What.** `src/indexing.rs`: `Ucs2Input` over `u8` as well as `u16` (`CodeUnit`). `src/api.rs`: `Text` says which of the
three a text is. Boa still hands over two-byte units.

**Tests.** `a_text_of_one_byte_characters_is_read_in_place` in `crates/rustkit-js/tests/regex_memory.rs`.

## Patch: a long list of alternatives is a balanced tree (`regex-alternatives`)

**Why.** Word lists and tokenizers have thousands of alternatives. Upstream nests each in the one before, and an optimizer
pass that asks about a whole subtree at every level takes time quadratic in the length of the list.

**What.** `src/parse.rs`, `make_alt`: a list of more than eight is halved until eight or fewer are left, and those nest as
before. The order in which alternatives are tried is the same, and a pattern of up to eight compiles to the same program.

**Tests.** `crates/rustkit-js/tests/regex_alternatives.rs`.

## Patch: a search passes over places where no match can start (`regex-first-unit`)

**Why.** With `utf16` every place of a text was an attempt. Finding the line ends of an editor's document
(`/\r\n?|\n/`) ran the matcher once for each character of it.

**What.** `src/firstunit.rs` (new): from the optimized pattern, the UTF-16 units a match can start with (a few units, a
set, or a fixed text), and a scan for the next one. `Regex::find_in` and `Regex::find_polled` go from one such place to
the next, unless they are asked for one place only (`sticky`, or a pattern anchored at the start). A pattern that can
match without reading, or that can start with half of a surrogate pair, with a character beyond U+FFFF, with a back
reference or with nearly anything (`.`, `[^a]`), is tried everywhere as before. The units that a scan passes over count
as steps as those of a single-character run do (32 to a step), so `poll` is asked in a long scan too. Texts of one-byte
characters are not scanned; HiWave's engine hands over two-byte units.

**Tests.** `crates/sg-regexp/tests/first_unit.rs` compares each search with one sticky attempt per place, which never
scans.

## Patches: what a pattern means, as Chrome 148 answers

All of these are pinned by `crates/rustkit-js/tests/regex_chrome148.rs` (and `crates/rustkit-js/tests/digits_without_sign.rs`): expressions and Chrome's recorded answers in
`regex_chrome148.txt`. The rules are ECMA-262's.

- **`regex-case`** (`src/unicode.rs`): without `u`, a character whose upper case is several characters, or is ASCII when
  the character is not, has no other case (`/\u1fb3/i`, `/\u017f/i`); a class takes in the characters with the same upper
  case, where upstream folded as with `u`.
- **`regex-class-sets`** (`src/parse.rs`, `src/emit.rs`): with `v`, `&&` and `--` work on single characters and strings
  alike and, with `i`, without case; an operand keeps its value whatever comes first; `\q{}` strings are tried longest
  first, and right to left in a lookbehind; a negated class of strings is an error; `\W`, `\P{}` and the like are
  inverted after the characters of the same case are added.
  Two things are Chrome's and not the specification's, both with `i`: a `\q{}` string of one character is folded and
  matches only that (`[\q{S}]` matches `s` alone), and `\p{ASCII}` has no other cases (U+212A is not in it).
- **`regex-unicode-sets`** (`src/parse.rs`): `v` has everything `u` has.
- **`regex-escapes`** (`src/parse.rs`, superseding `digits-without-sign` and `code-units`): `\u{...}` is an escape only with `u` or `v`, `\u` takes four digits and no sign,
  and a `\u` after an escaped lead surrogate need not be its trail. Look-ahead is a clone of the input, so
  `boa_parser` passes an iterator that clones cheaply.
- **`regex-names`** (`src/parse.rs`, `src/emit.rs`): a group name may hold characters beyond U+FFFF without `u`, and
  the names stand by the groups' numbers; upstream listed them as they are emitted, which in a lookbehind is last to
  first.
- **`regex-back-references`** (`src/parse.rs`): a reference inside its own group matches the empty string, also after the
  match went back into the group.
- **`regex-duplicate-names`** (`Node::BackRefAny`, `Insn::BackRefAny`): `\k<name>` with several groups of that name
  refers to the one that took part; upstream tried each, and one that took no part always matches. Two groups may share
  a name only in different alternatives of one parenthesis; upstream compared the nesting depth alone.
- **`regex-nested-loops`** (`src/classicalbacktrack.rs`): entering a nested loop preserves the enclosing turn's loop state for backtracking.
- **`regex-surrogates`** (`src/indexing.rs`, `src/classicalbacktrack.rs`): with `u`, a back reference does not end inside a surrogate pair, and matching does not start inside one.
- **`regex-syntax`** (`src/parse.rs`): `\b` and `\B` take no quantifier, and `{n,m}` counts to 2^31 - 1.
