# Patch: digits have no sign of their own (`digits-without-sign`)

**Why.** Rust's `from_str_radix` takes a leading `+` for part of the number, and num-bigint's takes `+`, `-` and
underscores between digits. Text went to them unchecked, so a sign passed for a digit: `"\x+1"`, `"\u+041"`,
`"\u{+41}"` and the same escapes in templates, names and regular expressions were characters, `Number("0x+1")` was 1,
`BigInt("0x-1")` was -1n and `BigInt("1_0")` was 10n. The language and Chrome for Testing 148.0.7778.216 refuse all of
them (an escape in a tagged template is `undefined`, in a regular expression without `u` or `v` it is the letter).

**What.** Every place that hands a script's text to such a parser checks the digits first:

- `boa_parser/src/lexer/string.rs`: `hex_value`, used for `\x`, `\u` and `\u{}` in strings and names, and by
  `template.rs` for the same three.
- `regress/src/parse.rs`: `\u`, `\u{}` and the second half of a surrogate pair, group names included (its patch `regex-escapes`).
  A `\u` that is no escape is an error with `v` as it is with `u`.
  When no low surrogate follows a high one, the pattern goes on at the `\u` and not behind it: `/\uD83D\u0041/` was
  read as `\uD83D` and the text `0041`.
- `boa_string/src/str.rs`: `to_number` after `0x`, `0o` and `0b`. A signed `inf` is NaN there, as an unsigned one was:
  `Number("-inf")` was -Infinity.
- `src/bigint.rs`: `JsBigInt::from_string`.
- `src/builtins/intl/number_format/mod.rs`: `js_string_to_fixed_decimal` after a prefix. Such a text now goes the way
  of every other text that is no number (a SyntaxError; Chrome prints "NaN").

Not changed, because their digits were checked already: number literals, `parseInt`, `unescape`, the URI functions,
`JSON.parse`, `\x` in a regular expression and array indices.

**Tests.** `crates/rustkit-js/tests/digits_without_sign.rs`, and `crates/sg-engine/tests/sg_against_boa/escapes.rs` for
the engine in the tree, which has the same parser. Expected values are Chrome for Testing 148.0.7778.216's.
