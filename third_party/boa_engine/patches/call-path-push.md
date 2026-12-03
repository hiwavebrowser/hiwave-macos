# Patch: a call's `this`, function and one argument are pushed in one opcode (`call-path`)

**Why.** CALL-PATH (jit_plan S0-2), second step. After `ReturnRegister` (see `call-path.md`) an
empty one-argument call still ran 8 opcodes, three of them `PushFromRegister`: the call's `this`
(undefined), the function and the argument, each its own dispatch.

**What.** Two opcodes in the reserved slots `Reserved57` and `Reserved58` (no other opcode's byte
moves): `PushTwo { a, b }` and `PushThree { a, b, c }`, each the same pushes as the
`PushFromRegister` run in order. The bytecompiler (`ByteCompiler::call`,
`push_undefined_this_and_function`) emits:

- `PushTwo(this, function)` for a method call (`o.m(...)`, `o?.m(...)`) and for a plain call whose
  function expression is read through `compile_expr_operand` (not a call, `new` or parenthesised
  expression, which leave their result on the stack), with no spread in the arguments;
- `PushThree(undefined, function, argument)` for such a plain call with exactly one argument that
  is an identifier. An identifier runs no code that could assign the function's register, so the
  function is still read first and the argument second, as before.

`eval(...)`, calls inside `with`, spread calls and `new` compile as before. Files:
`src/bytecompiler/mod.rs`, `src/vm/opcode/mod.rs`, `src/vm/opcode/control_flow/return.rs`, with the
opcodes' arms in `src/vm/code_block.rs` and `src/vm/flowgraph/mod.rs`. Marked
`HIWAVE PATCH (call-path)`.

**Tests.** `crates/rustkit-js/tests/call_path_opcodes.rs`: an empty one-argument call runs 6
opcodes (was 8). `crates/rustkit-js/tests/call_path_semantics.rs`: `this` in strict and sloppy
code, method receivers, the order the function and the argument are read in, `eval`, `with` and
spread calls. Both run in `cargo test -p rustkit-js`.
