//! What is not built must stop the program, not answer.
use super::*;

/// What the library does not have yet. Each of these runs in the fork; here each one must stop as unsupported and
/// never print an answer, because any answer would be the wrong one.
const NOT_BUILT: &[&str] = &[
    "print(typeof Map);",
    // The fork's list has the entry points of its own shell in it, which are not the program's business.
    "print(Object.getOwnPropertyNames(globalThis).length);",
    "print(typeof Object.getOwnPropertyDescriptors(globalThis));",
    "var s = new Set();",
    "print(Math.sumPrecise([1, 2]));",
    "print(JSON.stringify({}));",
    "print(parseInt('12'));",
    "if (typeof Promise !== 'undefined') print('has promises'); else print('none');",
    "print([1, [2]].flat().length);",
    "print(typeof [].flatMap);",
    "print('keys' in [] && typeof [].keys);",
    "print(Object.fromEntries([['a', 1]]).a);",
    "print(Array.from('ab').length);",
    "print((5).toFixed(2));",
    "print((255).toString(16));",
    "print('abc'.toUpperCase());",
    "print(typeof 'abc'.split);",
    "print('abc'.constructor === Object);",
    "print('sumPrecise' in Math && typeof Math.sumPrecise);",
    "print(Object(1) + 1);",
    "print('' + Object('s'));",
    "print(Object.getOwnPropertyDescriptor(globalThis, 'JSON').writable);",
    "print(typeof Object.getOwnPropertyDescriptors(Array.prototype).flat.value);",
    "Object.defineProperty(Array.prototype, 'flat', {value: 1}); print([].flat);",
    "Object.defineProperties(globalThis, {Map: {value: 1}}); print(Map);",
    "'use strict'; Object.freeze(Array.prototype); try { Array.prototype.flat = 1; print('assigned'); } catch (e) { print('threw'); }",
    "'use strict'; try { 'str'.trim = 1; print('assigned'); } catch (e) { print('threw'); }",
    "var s = 'str'; s.trim = 1; print('kept going');",
    "var f = new Function('return 1'); print(f());",
    "print((function() { return 1; }).toString().length > 0);",
    "var a = [1]; a.constructor = {}; print(a.map(function(v) { return v; }).length);",
    "var o = {valueOf: Number.prototype.valueOf};",
    "var e = new Error('m'); print(typeof e.stack);",
    "print(typeof console);",
    // Found by review: each of these answered, and not as Chrome does.
    "var o = {a: 1}; print(delete o?.a, 'a' in o);",
    "var n = null; print(delete n?.a.b);",
    "try { print((function () { return arguments.length; }).apply(null, new Array(70000))); } catch (e) { print(e.name); }",
    "function sloppy() {} try { print(sloppy.caller); } catch (e) { print('threw'); }",
    "function strict() { 'use strict'; } try { strict.arguments = 1; print('assigned'); } catch (e) { print('threw'); }",
    "print(typeof Error.captureStackTrace);",
    "print(Error.stackTraceLimit);",
    "function f() { 'use strict'; return arguments; } var a = f(1); try { a.callee = 1; print('assigned'); } catch (e) { print('threw'); }",
    "var a = [1]; a.constructor = {}; a.constructor[Symbol.species] = function () { return {length: 0}; }; print(a.map(function (x) { return x; }).length);",
    // An arguments object's `Symbol.iterator` is a function with the right name that cannot be called yet.
    "(function () { arguments[Symbol.iterator](); print('called'); })();",
    "(function () { print(arguments[Symbol.iterator] === Array.prototype.values); })();",
    // Sealing and freezing change every property, the ones that are not there yet too.
    "Object.freeze(Array.prototype); var a = []; a.flat = 1; print(a.flat);",
    "print(Object.isFrozen(Object.seal(String.prototype)));",
];

#[test]
fn what_the_library_lacks_stops_the_program_instead_of_answering() {
    must_stop(NOT_BUILT);
}
