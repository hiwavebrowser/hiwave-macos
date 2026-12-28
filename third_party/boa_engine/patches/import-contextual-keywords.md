# Patch: contextual keywords `of` and `async` in import specifiers (`import-contextual-keywords`)

**Why:** `boa_parser` lexes `of` and `async` as `TokenKind::Keyword`, so `ImportSpecifier` forced an `as` alias for `import { of }` and `import { async }` even though both are valid `ImportedBinding` identifiers in ES modules.

**What:** Allow `Keyword::Of` and `Keyword::Async` as unaliased `ImportSpecifier` and default `ImportedBinding` in `third_party/boa_parser/src/parser/statement/declaration/import.rs`.

**Tests:** `crates/sg-engine/tests/sg_against_boa/modules.rs` (`modules::modules_answer_as_chrome_does`, case `names of the language`).
