# Patch: a caller of the parser can check a literal's pattern itself (`regexp-by-caller`)

**Why.** The lexer parses each regular expression literal to see whether it is one, and throws the result away. The
in-tree engine (`sg-bytecode`) checks patterns with a parser of its own (`sg-regexp`), which gives Chrome's words for what is
wrong, so the work was done twice and by two sets of rules.

**What.** `boa_parser`: `Parser::set_regexp_by_caller()`. The lexer then takes a literal's pattern as it stands; where the
literal ends and which flags there are is checked as before. A parser that does not call it behaves as before.

**Tests.** `a_literal_s_pattern_is_checked_here` in `crates/sg-bytecode/tests/compile.rs`.
