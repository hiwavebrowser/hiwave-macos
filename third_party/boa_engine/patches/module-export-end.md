# Patch: a module may end with `export { a }`, and `export default async () => 1` (`module-export-end`)

**Why.** Without a semicolon, `export { a }` as a module's last statement was a syntax error, and the module did not load.
So was `export default async` with an arrow function or a variable named `async`.

**What.** `boa_parser`, `parser/statement/declaration/export.rs`: after the braces the source may end, and only
`async function` on one line starts a declaration. `parser/expression/assignment/mod.rs`: a script or module may end
after a variable named `async`.

**Tests.** `crates/rustkit-js/tests/module_export_end.rs`.
