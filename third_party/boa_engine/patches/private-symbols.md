# Patch: symbols no script can see (`private-symbols`)

**Why.** The DOM bindings keep a node's record on its wrapper under a symbol. `Object.getOwnPropertySymbols(el)`,
`Reflect.ownKeys(el)` and any trap of `new Proxy(el, handler)` gave a page that symbol, and with it the record.

**What.** `JsSymbol::new_private` makes a symbol whose hash has its top bit set, for the host only; no built-in makes
one. A property it keys reads and writes as any other, inline caches included. `Shape::keys` leaves it out, so no
list of own keys has it, and `Object.freeze` does not touch it. A proxy answers for it as an object without the
property and calls no trap (V8's private symbols do the same).

**Tests.** `crates/rustkit-js/tests/private_symbols.rs`; `crates/rustkit-bindings/src/node_slot_tests.rs`.
