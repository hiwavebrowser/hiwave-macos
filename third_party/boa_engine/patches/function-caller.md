# Patch: sloppy `Function.prototype.caller` returns the calling function (`function-caller`)

**Why.** Boa installed `%ThrowTypeError%` for `Function.prototype.caller`, so every read threw `TypeError`. In sloppy mode a running ordinary function's `.caller` is the function that called it. `language/arguments-object/10.6-13-a-2.js` and `10.6-13-a-3.js` call `arguments.callee.caller` and expect that function.

**What.** Marked `HIWAVE PATCH (function-caller)`. `%Function.prototype%.caller` keeps `%ThrowTypeError%` as both getter and setter. Each sloppy ordinary constructor gets a non-enumerable own `caller` accessor. That getter throws `TypeError` unless the receiver is a sloppy ordinary constructor of the current realm. If that function is not on the stack, the getter returns `null`. Otherwise it walks the shadow stack: `call` and `apply` trampolines are skipped, any other native caller yields `null`, and a sloppy ordinary caller of this realm is returned. A strict, generator, or async caller yields `null`. Strict functions keep the prototype thrower.

**Tests.** `cargo test -p sg-engine sloppy_arguments_callee_caller_is_the_calling_function`. `cargo test -p sg-engine function_prototype_caller_keeps_the_throw_type_error_accessor`.
