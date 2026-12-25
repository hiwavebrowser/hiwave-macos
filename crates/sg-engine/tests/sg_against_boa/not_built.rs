//! What is not built must stop the program, not answer: the language, and the parts of the library that have no
//! file of their own here. A part with a file keeps its own list there.
use super::*;

/// What the library does not have yet. Each of these runs in the fork; here each one must stop as unsupported and
/// never print an answer, because any answer would be the wrong one.
const NOT_BUILT: &[&str] = &[
    // The fork's list has the entry points of its own shell in it, which are not the program's business.
    "print(Object.getOwnPropertyNames(globalThis).length);",
    "print(typeof Object.getOwnPropertyDescriptors(globalThis));",
    "print(Math.sumPrecise([1, 2]));",
    "try { print(Object.fromEntries('ab')); } catch (e) { print(e.name); }",
    "print(typeof Object.groupBy);",
    "print('sumPrecise' in Math && typeof Math.sumPrecise);",
    "print(typeof Object.getOwnPropertyDescriptors(Math).sumPrecise.value);",
    "Object.defineProperty(Math, 'sumPrecise', {value: 1}); print(Math.sumPrecise);",
    // Sealing and freezing change every property, the ones that are not there yet too.
    "'use strict'; Object.freeze(Math); try { Math.sumPrecise = 1; print('assigned'); } catch (e) { print('threw'); }",
    "Object.freeze(Math); var a = Object.create(Math); a.sumPrecise = 1; print(a.sumPrecise);",
    "var f = new Function('return 1'); print(f());",
    "print((function() { return 1; }).toString().length > 0);",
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
    // `%IteratorPrototype%` has its helpers, a `constructor` and a tag in Chrome; none is built.
    "print(typeof [].values().map);",
    "var IP = Object.getPrototypeOf(Object.getPrototypeOf([].values())); print(typeof IP.constructor);",
    "var IP = Object.getPrototypeOf(Object.getPrototypeOf([].values())); print(Object.prototype.toString.call(Object.create(IP)));",
    "var IP = Object.getPrototypeOf(Object.getPrototypeOf([].values())); try { IP.constructor = 1; print('assigned'); } catch (e) { print(e.name); }",
];

#[test]
fn what_the_library_lacks_stops_the_program_instead_of_answering() {
    must_stop(NOT_BUILT);
}
