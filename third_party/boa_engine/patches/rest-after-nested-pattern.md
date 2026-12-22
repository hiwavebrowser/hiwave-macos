# Patch: a rest element leaves out keys that have a nested pattern (`rest-after-nested-pattern`)

**Why.** `var { a: { x }, ...rest } = { a: { x: 1 }, b: 2 }` put `a` into `rest` as well as `b`.

**What.** `src/bytecompiler/declaration/declaration_pattern.rs`: a key with a nested pattern joins the keys the rest
element leaves out, as a key with a plain name does. In `boa_ast`, `ObjectPattern::has_rest` counts `...o.p`.

**Tests.** `crates/rustkit-js/tests/rest_after_nested_pattern.rs`.
