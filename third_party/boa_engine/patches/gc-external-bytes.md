# Patch: compiled code and source text are charged to the collector (`gc-external-bytes`)

**Why.** IDLE-GROWTH (#1803 follow-up). A compiled script's source text, and each code block's
bytecode, constants and tables, are malloc outside the collector's boxes. The collector ran only
when its boxes' bytes passed the threshold (64 MiB floor, `gc-threshold-policy` in boa_gc), and that
malloc was several times the boxes' size. A page evaluating many different strings (`eval`,
`new Function`, string timers), and the engine's own per-turn host scripts before #1803, piled up
hundreds of MB between collections. Every script also kept its source text at the parser's starting
capacity of 4096 code units (8 KiB), however short the text was.

**What.**
- boa_gc: `ExternalBytes`, a charge a value holds for memory it owns outside its box (see
  `third_party/boa_gc/PATCHES.md`, `gc-external-bytes`).
- `vm/code_block.rs`: `CodeBlock::external` charges `CodeBlock::heap_bytes()` (bytecode, constants,
  bindings, handlers, inline caches, literal sites, global tables, mapped-argument indices), set in
  `ByteCompiler::finish` (`bytecompiler/mod.rs`) once the tables are in place. An empty block
  (`CodeBlock::new`) charges nothing. A clone charges its own copy.
- `spanned_source_text.rs`: the shared source text (`Inner`) is shrunk to fit and charges its heap
  bytes while any code block or script holds it.
- boa_ast `source_text.rs`: `SourceText::shrink_to_fit` and `SourceText::heap_bytes`.

**Tests.** `crates/rustkit-js/tests/eval_unique_bounded.rs`: with a 2 MiB floor, 10000 unique
evals raise peak live memory by 11.6 MB without the patch (6 collections); with it, by about 4 MB
(12 collections); the bound is 8 MiB.
