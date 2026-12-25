# Patch: a `switch` statement's `default` clause is walked once (`switch-default-once`)

**What.** `Switch::cases()` holds every clause of a `switch` statement, the `default` one too. Four passes in
`boa_ast` walked `cases()` and then asked for `Switch::default()` and walked that clause again: `VarDeclaredNames`
(`var_declared_names`), the label check (`check_labels`), `VarScopedDeclarations` (`var_scoped_declarations`) and the
annex-B function names (`annex_b_function_declarations_names`). The two that return lists reported a `default` clause's
declarations twice, the second time after those of the clauses that follow it in the source. Each pass now walks the
clauses once, in source order.

**Where.** `boa_ast`: `src/operations/mod.rs`, the four `visit_switch` functions.

**Not changed.** What a script does: a name declared twice is one binding, and the set and the yes-or-no answers of the
other two passes never showed the second visit.

**Tests.** `crates/rustkit-js/tests/switch_default_walked_once.rs`: a case for each of the four passes, one of them with
the `default` clause between two others. Red without this patch: 2 of 4 (the two passes that return lists).
