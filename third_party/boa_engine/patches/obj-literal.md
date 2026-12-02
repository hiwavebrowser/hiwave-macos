# Patch: an object literal is made from a template of its shape (`obj-literal`)

**What.** `compile_object_literal` (`src/bytecompiler/expression/object_literal.rs`) emitted
`StoreEmptyObject` and one `DefineOwnPropertyByName` per property, each a full
`__define_own_property__` with a built descriptor and a shape transition lookup. A literal whose
properties are all plain data properties with string keys (`name: value`, shorthand `name`; no
`__proto__`, computed key, method, accessor, spread or array-index key) now compiles to
`StoreObjectLiteral { dst, site }` and one `StoreLiteralSlot { object, value, slot }` per property,
in source order. A repeated key keeps its first slot and takes its last value, as the defines did.
Every other literal compiles as before.

`CodeBlock::literal_sites` holds one `LiteralSite` per such literal: its keys, and an
`ObjectTemplate` built the first time the site runs in a realm (the realm's ordinary object
template plus the keys, each writable, enumerable and configurable). That is the shared shape the
defines reach, so inline caches see the same shapes either way. The template is kept with its
realm's base shape address; it holds that shape through its shape chain, so the address cannot be
reused while cached, and a site run in another realm rebuilds it. The two opcodes take
`Reserved1` and `Reserved2`. Marked `HIWAVE PATCH (obj-literal)`.

Nothing can observe the object between `StoreObjectLiteral` and its last `StoreLiteralSlot` (its
slots hold `undefined` until then): it is in a register, unnamed, until the literal's value is
used; a throw or a `yield` in a value leaves it unreachable or still unnamed.

Pin: `crates/rustkit-js/tests/object_literal.rs` runs `object_literal_probe.js`: key order,
attributes, a repeated key, evaluation order, a throw part-way, a `yield` inside, a literal from a
function called 1000 times, both `__proto__` forms (shorthand: an own property; string key: the
prototype), and each declined form (array-index keys, `__proto__: v`, an accessor, a computed
symbol key, spread), against Chrome for Testing 148.0.7778.216's result for the same file
(`tools/parity_oracle/object_literal_log.mjs`). A second test runs the same literals in two realms
and back: each takes its own realm's `Object.prototype`.
