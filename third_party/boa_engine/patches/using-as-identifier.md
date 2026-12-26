# Patch: `using` is an identifier when it is not a declaration (`using-as-identifier`)

**Why.** `using` is a contextual keyword. `using x = resource` is a declaration, but `using[x]`,
`using` followed by a line terminator, and `for (using of ...)` use `using` as an identifier.
Boa treated every `using` at the start of a statement as a declaration, and the primary
expression parser did not accept `using` as an identifier. Node accepts those three forms.

**What.** `StatementListItem` parses a `using` declaration only when the next token is on the
same line and can start a BindingIdentifier (`using_starts_declaration`). `peek(0)` skips a
line terminator before `using`, so that lookahead counts the token after `using` at skip 1 or
skip 2. A `[` or `{` after `using` is not a declaration: UsingDeclaration BindingList is
`[~Pattern]`. The for-head parser does the same. `for (using of iterable)` stays
an identifier. The for-head lookahead uses `peek(1)` and `peek(2)`, because
`peek` already skips a line terminator before `using`. A classic
`for (using of = value; ; )` is a using declaration whose binding name is
`of`. `for (using of; ; )` is a SyntaxError: a using declaration needs an
initializer. A using declaration in a for-in head is a SyntaxError.
Primary expressions accept `Keyword::Using` as an identifier, as they already do
for `let` and `of`. Marked `HIWAVE PATCH (using-as-identifier)`.

**Tests.** `crates/sg-engine/src/tests.rs` `using_is_an_identifier_when_it_is_not_a_declaration`:
element access, a line split, and `for (using of ...)` each end `# ok`.
`for (using x in ...)` ends `# throw SyntaxError`.
`for (using of = null; ; )` ends `# ok`.
`using_for_head_after_a_line_break_keeps_the_identifier` prints `6`.
`using_declaration_in_a_classic_for_head_needs_an_initializer` ends
`# throw SyntaxError`. A real `using x = ...` declaration is unchanged.
The upstream parser test `using_no_destructuring_array` now expects
`using [a, b] = resource` to parse as element assignment.
