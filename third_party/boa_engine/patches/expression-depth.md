# Patch: one bound for total expression depth (`expression-depth`)

**What.** The parser counts the native stack that a recursive pass over the finished tree (drop, scope analysis, compile) may
need, and stops with the same catchable `RangeError` as `native-recursion` when it is more than the thread's stack budget.
`Cursor::height` is that figure for the deepest path of the trees parsed so far: `STACK_PER_LINK` for a link of a left-nested
chain, `STACK_PER_LEVEL` for a level of any other nesting. Trees side by side do not add up. It replaces `MAX_CHAIN`, which
bounded one chain; `MAX_HEIGHT` keeps its 8,192 links as the most on any thread.

**Where.** `boa_parser`: `parser/cursor/mod.rs` (`enter`, `leave`, `begin_chain`, `link`, `end_chain`), `enter` and `leave`
around the productions that called `check_depth`, and `link` in the loops that build a chain (`||` nests to the right and
recurses instead). The parser's probe (`set_stack_probe`) answers with the stack in use and the budget.

A thread that parses page scripts should set its budget (`rustkit_js::set_thread_native_stack_budget`); without one it is 1 MiB,
455 links.

**Tests.** `crates/rustkit-js/tests/expression_depth.rs`. Its ignored test `stack_per_level` measures the two constants.
