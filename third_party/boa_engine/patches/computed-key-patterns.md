# Patch: a computed key in a pattern that was read as an object literal (`computed-key-patterns`)

**Why.** `({ [key]: value = 1 }) => value` and `({ [key]: v = 1 } = obj)` were syntax errors, so a script with one did not
run at all. An arrow function's parameters and an assignment's target are read as an object literal first
(`ObjectLiteral::to_pattern`), and that conversion gave up on a computed key with a default or a nested pattern. The
same patterns in `var`, `let` and ordinary functions have their own parser and worked.

**What.** `third_party/boa_ast/src/expression/literal/object.rs`: both cases keep the key's expression.

**Tests.** `crates/rustkit-js/tests/computed_key_patterns.rs`.
