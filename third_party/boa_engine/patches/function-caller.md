# Patch: sloppy `Function.prototype.caller` returns the calling function (`function-caller`)

**Why.** Boa installed `%ThrowTypeError%` for `Function.prototype.caller`, so every read threw `TypeError`. In sloppy mode a running ordinary function's `.caller` is the function that called it. `language/arguments-object/10.6-13-a-2.js` and `10.6-13-a-3.js` call `arguments.callee.caller` and expect that function.

**What.** Marked `HIWAVE PATCH (function-caller)`. `%Function.prototype%.caller` keeps `%ThrowTypeError%` as both getter and setter. Each sloppy ordinary constructor gets a non-enumerable own `caller` accessor. The getter is one function per realm. That getter throws `TypeError` unless the receiver is a sloppy ordinary constructor of the current realm. If that function is not on the stack, the getter returns `null`; inside a generator or async function the search ends at that function's own frame. Otherwise it walks the shadow stack: `call` and `apply` trampolines are skipped, any other native caller yields `null`, and a sloppy ordinary caller of this realm is returned. A strict, generator, or async caller yields `null`. Strict functions keep the prototype thrower.

A sloppy function's own property names include `caller`. Hosts that list `Object.getOwnPropertyNames(f)` or `Reflect.ownKeys(f)` see that name. The spec only forbids an own `caller` on strict, generator, async, and built-in functions.

**Tests.** `cargo test -p sg-engine sloppy_arguments_callee_caller_is_the_calling_function`. `cargo test -p sg-engine function_prototype_caller_keeps_the_throw_type_error_accessor`. `cargo test -p sg-engine sloppy_functions_share_one_caller_getter`. `cargo test -p sg-engine caller_inside_a_generator_looks_no_further_than_its_frame`.
