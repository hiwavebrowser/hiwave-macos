# Patch: a function declared in a block is hoisted whatever else the function declares (`block-function-hoisting`)

**Why.** In sloppy code `{ function t() {} } t()` works, because the function is also a `var` (Annex B.3.2). Two cases
failed. A `let t` or `for (let t ...)` in a later, unrelated block undid it, which minified code with its short names
runs into. And in a function with a default parameter the value went to a global of that name and the function's own `t`
stayed `undefined`.

**What.** `third_party/boa_ast/src/operations/mod.rs`: a scope removes only the names declared inside it
(`AnnexBFunctionDeclarationNamesVisitor::shadow`). `src/bytecompiler/function.rs`: the variable scope is the body's own
when the parameters contain an expression, and `src/bytecompiler/mod.rs` writes the function there.

**Tests.** `crates/rustkit-js/tests/block_function_hoisting.rs`.
