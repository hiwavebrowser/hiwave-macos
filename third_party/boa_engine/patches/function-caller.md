# Patch: `caller` and `arguments` of a sloppy function, as Chrome has them (`function-caller`)

**Why.** Boa installed `%ThrowTypeError%` for `caller` and `arguments` of `Function.prototype`, so every read threw `TypeError`. Pages and libraries read and write both on sloppy functions, and list their own property names. `language/arguments-object/10.6-13-a-2.js` and `10.6-13-a-3.js` call `arguments.callee.caller`.

**What.** Marked `HIWAVE PATCH (function-caller)`. `Function.prototype` has four functions, `get caller`, `set caller`, `get arguments`, `set arguments`. A function has neither name as a property of its own. All four throw `TypeError` unless the receiver is a sloppy ordinary function of the accessor's realm. For one:

- The setters do nothing.
- `caller` is `null` if the function is not on the stack; inside a generator or async function the search ends at that function's own frame. Otherwise it walks the shadow stack: `call` and `apply` are skipped, any other native caller yields `null`, and a sloppy ordinary caller of this realm is returned. A strict, generator, or async caller yields `null`.
- `arguments` is `null` if the function is not on the stack, and otherwise a new arguments object with what the innermost call was passed. Two differences from Chrome: a parameter assigned since the call keeps the passed value, and a function with a default or rest parameter gives `null`.

**test262.** The specification wants one `%ThrowTypeError%` for all four accessors. The 8 runs that check it (four files, sloppy and strict) fail, in Chrome 148 as well: `Function/prototype/arguments/prop-desc.js`, `Function/prototype/caller/prop-desc.js`, `Function/prototype/caller-arguments/accessor-properties.js` and `ThrowTypeError/unique-per-realm-function-proto.js`, all in `test/built-ins`.

**Tests.** `cargo test -p sg-engine caller`, `cargo test -p sg-engine function_arguments`.
