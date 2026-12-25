# Patch: lists of declarations refer to the tree, and declared names are a set (`declaration-lists`)

**Files.** `third_party/boa_ast/src/operations/mod.rs` (`VarScopedDeclaration`, `var_scoped_declarations`, the Annex B
collector), `third_party/boa_ast/src/name_set.rs` (new), `third_party/boa_ast/src/scope_analyzer.rs` and
`third_party/boa_engine/src/bytecompiler/declarations.rs` (declaration instantiation),
`third_party/boa_engine/src/module/source.rs`. The vendored crates' licence is unchanged (Unlicense OR MIT); this is
HiWave's patch.

**Why.** `var_scoped_declarations` returned owned declarations: a copy of each function declared in the scope with its
whole body, and of each `var` with its initializer. Scope analysis and the bytecode compiler ask for that list for every
function, so a body was copied once for each function around it, twice over, and a program written as one function was
copied whole while the original was still held. And the names of declared functions, and those a scope declares beside
functions in its blocks, were looked up by walking a list, so n declarations in one scope took n x n / 2 comparisons.

**What.** `VarScopedDeclaration<'a>` holds references, as `LexicallyScopedDeclaration<'a>` does. The names are in a
`NameSet`, a hash set that counts its lookups in debug builds (`names_compared`). Orders are unchanged: they come from
the lists of declarations, not from the names. The Annex B collector looks at what a block declares only when it found
a function in it.

**Re-applying on a Boa update.** A new use of `var_scoped_declarations` borrows the tree for as long as it keeps the
list. A new membership test on declared names goes through `NameSet`.

**Pin.** `crates/rustkit-js/tests/declaration_lists.rs`: names compared for 2,000 functions at the top level, in a
function, in strict code, in a direct eval and in a block; bytes allocated for a list; bytes allocated for one body
inside 1 and 11 functions; and what duplicate, hoisted and shadowed declarations mean.
