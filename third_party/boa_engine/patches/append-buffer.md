# Patch: string building in a loop is linear (`append-buffer`)

**Why.** Every `s += c` copied all of `s`.

**What.** `JsValue::add`, `ConcatToString` and `String.prototype.concat` pass the strings themselves to
`JsString::concat_strings`, which can add to a long one's buffer. The buffer is in the string crate: see
`append-buffer` in `third_party/boa_string/PATCHES.md`.

**Tests.** `crates/rustkit-js/tests/string_building.rs`.
