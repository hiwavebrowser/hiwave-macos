# Patch: which block function is hoisted, and one named `arguments` (`block-functions-by-declaration`)

**Why.** After `block-function-hoisting` the compiler still knew hoisted functions by name. With `{ function t() {} }`
and, elsewhere in the function, `{ let t; { function t() {} } }`, the second one was written to the outer `t` too. A block
function named `arguments` could be written to a global.

**What.** In `boa_ast`, `annex_b_function_declarations` returns each declaration's identifier, whose span tells two of one
name apart, and `compile_decl` looks for that one. `hoisted_block_functions` holds steps 29.a.i-ii of
`FunctionDeclarationInstantiation` for the scope analysis and the compiler. One named `arguments` stays in its block in a
function that has an arguments object, as the specification and test262 (`block-decl-func-skip-arguments`) say. Chrome
writes it over the object; the test names the cases that differ.

**Tests.** `crates/rustkit-js/tests/block_functions_by_declaration.rs`.
