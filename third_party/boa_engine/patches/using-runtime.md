# Patch: `using` declarations dispose their resources (`using-runtime`)

**Files.** `third_party/boa_engine/src/vm/opcode/dispose.rs` (new), `vm/opcode/mod.rs`,
`vm/mod.rs`, `vm/call_frame/mod.rs`, `vm/code_block.rs`, `vm/flowgraph/mod.rs`,
`vm/opcode/control_flow/throw.rs`, `vm/opcode/control_flow/return.rs`,
`vm/opcode/generator/mod.rs`, `builtins/disposable_stack/mod.rs`,
`bytecompiler/mod.rs`, `bytecompiler/env.rs`, `bytecompiler/jump_control.rs`,
`bytecompiler/function.rs`, `bytecompiler/class.rs`, `bytecompiler/module.rs`,
`bytecompiler/statement/block.rs`, `bytecompiler/statement/loop.rs`,
`bytecompiler/statement/break.rs`, `bytecompiler/statement/continue.rs`,
`bytecompiler/statement/mod.rs`, `third_party/boa_ast/src/statement/iteration/mod.rs`,
`third_party/boa_ast/src/scope_analyzer.rs`, `third_party/boa_ast/src/operations/mod.rs`,
`third_party/boa_parser/src/parser/statement/iteration/for_statement.rs`,
`third_party/boa_parser/src/parser/statement/declaration/tests.rs`.

**What.** A `using` declaration now calls `AddDisposableResource` with the sync hint before the
binding is initialized, and `DisposeResources` runs last to first when the block, function body,
class constructor, static block, module, classic `for` head, or `for-of` iteration ends. The
disposal stack lives on the call frame, so a generator `yield` keeps the resource until the
generator finishes. A block whose bindings are all local still gets a disposal stack, because
that block has no runtime environment. `null` and `undefined` are unused. A non-object, or an
object with no callable `Symbol.dispose`, is a `TypeError`. A throw from the body still disposes,
and a later disposer throw is chained as `SuppressedError`, including when the body already threw.
A throw from a callee still disposes the caller's `using` stacks. `break`, `continue`, `return`, and a
caught throw dispose the stacks opened inside the jump or the handler. A `using` binding is
immutable, so an assignment to it is a `TypeError`.

A `for (using x of ...)` body handler is pushed before that iteration's dispose stack, so a body
throw disposes the iteration with the pending completion. The normal-path `DisposeScope` sits after
that handler, so a disposer throw does not re-enter it. That throw still closes the iterator, then
rethrows. A `return` saves the return value across disposal, because a disposer call clears it.

A `finally` block runs while the throw it will rethrow stays pending. A nested call that returns
leaves that throw pending. A `return` from the frame that owns the throw discards it, so
`finally { return ... }` still wins over the earlier throw.

`for (using x of ...)` and `for (await using x of ...)` parse. A `using` declaration in a
`for-in` head is a SyntaxError. `for (using x = ...)` and, in an async function,
`for (await using x = ...)` parse. The three upstream `boa_parser` tests that parsed a top-level
script `using` declaration now parse a module, because a script rejects that declaration.

**Not changed.** `await using` still skips async dispose. That needs `await` and is a separate row.

**Pin.** `crates/sg-engine/src/tests.rs`: disposal at block exit, and `using x = 1` is a
`TypeError`. The same file also pins that both `await using` for heads parse in an async
function, that a `for (using x of ...)` disposer throw is caught, that a body throw plus a
disposer throw is a `SuppressedError` that keeps the body error, and that generator `return(9)`
keeps the value after disposal. Chrome 159.0.8154.108 agrees on those cases, on last-to-first
order, on dispose after `break`, `continue`, `return`, and a throw, and on
`for (using x of ...)` disposing each iteration. `crates/rustkit-js/tests/using_bindings.rs` now
holds the `for (using x of ...)` case.
