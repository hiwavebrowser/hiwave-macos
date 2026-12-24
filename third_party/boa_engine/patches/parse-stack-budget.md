# Patch: a caller can give one parse its own native-stack budget (`parse-stack-budget`)

**Why.** A parse outside a Boa entry is held to 1 MiB of stack from where it starts (`native-recursion`), because
the process-wide probe has no entry to measure from. The in-tree engine (`sg-bytecode`) parses with this crate and has
no Boa entry, so on a script thread with 16 MiB an ordinary nested program failed as too deep in a debug build.

**What.** `boa_parser`: `Parser::set_stack_budget(bytes)`; the cursor's `check_depth` measures from the cursor's own
start against it, and the bound on an expression's counted depth (`expression-depth`) is the same budget, up to that
patch's own limit. A parser that does not call it behaves as before.

**Tests.** `crates/sg-bytecode/tests/compile.rs` (`a_parse_may_use_the_stack_it_is_given_and_no_more`,
`a_long_expression_is_held_to_the_stack_it_is_given`).
