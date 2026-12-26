# Patch: a regular expression reads the interrupt word as it matches (`regex-steps`)

**Why.** The interrupt word is read at calls and loop back-edges (`interrupt`). A match is one native call, so a stop
took effect when the match ended.

**What.** `regress` counts its steps and asks the caller every 4,096 of them (`Regex::find_polled`; what a step is:
`third_party/regress/PATCHES.md`). `src/builtins/regexp/mod.rs`: `RegExp::find` runs every match, in
`RegExpBuiltinExec` and in the fast global `@@match`, and passes the interrupt check as that question. The stop flag is the imported `RefCell`. A stop leaves
`lastIndex` and the legacy statics as they were and cannot be caught. `RegExpExec` asks too when it
matches without a call to `exec`. `src/vm/mod.rs`: `check_interrupt_uncounted` is
`check_interrupt` without its unit of work, so the work counters do not change.

**Tests.** `crates/rustkit-js/tests/regex_steps.rs`.
