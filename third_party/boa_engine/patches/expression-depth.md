# Patch: one bound for total expression depth (`expression-depth`)

**What.** `MAX_CHAIN` (`native-recursion`) bounds the links of all left-nested chains on one path of the finished tree, not
of one chain. `Cursor` keeps the count (`begin_chain`, `link`, `end_chain` in `boa_parser`'s `parser/cursor/mod.rs`), and
every loop that builds such a chain uses it: the binary, comma, logical and relational expressions, member and call
expressions. Expressions side by side do not add up. Over the bound is the same catchable `RangeError`.

**Tests.** `crates/rustkit-js/tests/expression_depth.rs`.
