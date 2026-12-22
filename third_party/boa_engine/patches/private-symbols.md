# Patch: symbols no script can see (`private-symbols`)

**Why.** The DOM bindings keep a node's record on its wrapper under a symbol, which is the bindings' own.

**What.** `JsSymbol::new_private` makes a symbol whose hash has its top bit set, for the host only; no built-in makes
one. A property it keys reads and writes as any other, inline caches included. The key list of a shape
(`PropertyTable::keys_cloned_n`) leaves it out as it is built, so no
list of own keys has it, and `Object.freeze` does not touch it. A proxy answers for it as an object without the
property and calls no trap, as with V8's private symbols. Unlike those, it is found through the prototype chain, as
any property is.

**Tests.** `crates/rustkit-js/tests/private_symbols.rs`; `crates/rustkit-bindings/src/node_slot_tests.rs`.
