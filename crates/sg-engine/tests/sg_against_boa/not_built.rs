//! What is not built must stop the program, not answer: the language, and the parts of the library that have no
//! file of their own here. A part with a file keeps its own list there.
use super::*;

/// What the library does not have yet. Each of these runs in the fork; here each one must stop as unsupported and
/// never print an answer, because any answer would be the wrong one.
const NOT_BUILT: &[&str] = &[
    // The fork's list has the entry points of its own shell in it, which are not the program's business.
    "print(Object.getOwnPropertyNames(globalThis).length);",
    "print(typeof Object.getOwnPropertyDescriptors(globalThis));",
    "print(new Date(0).toLocaleDateString());",
    "print('toLocaleDateString' in Date.prototype && typeof Date.prototype.toLocaleDateString);",
    "print(typeof Object.getOwnPropertyDescriptors(Date.prototype).toLocaleDateString.value);",
    "Object.defineProperty(Date.prototype, 'toLocaleDateString', {value: 1}); print(Date.prototype.toLocaleDateString);",
    // Sealing and freezing change every property, the ones that are not there yet too.
    "'use strict'; Object.freeze(Date.prototype); try { Date.prototype.toLocaleDateString = 1; print('assigned'); } catch (e) { print('threw'); }",
    "Object.freeze(Date.prototype); var a = Object.create(Date.prototype); a.toLocaleDateString = 1; print(a.toLocaleDateString);",
    "var f = new Function('return 1'); print(f());",
    "print((function() { return 1; }).toString().length > 0);",
    "var e = new Error('m'); print(typeof e.stack);",
    "print(typeof console.context);",
    // Found by review: each of these answered, and not as Chrome does.
    "var o = {a: 1}; print(delete o?.a, 'a' in o);",
    "var n = null; print(delete n?.a.b);",
    "try { print((function () { return arguments.length; }).apply(null, new Array(70000))); } catch (e) { print(e.name); }",
    "function sloppy() {} try { print(sloppy.caller); } catch (e) { print('threw'); }",
    "function strict() { 'use strict'; } try { strict.arguments = 1; print('assigned'); } catch (e) { print('threw'); }",
    "function f() { 'use strict'; return arguments; } var a = f(1); try { a.callee = 1; print('assigned'); } catch (e) { print('threw'); }",
];

#[test]
fn what_the_library_lacks_stops_the_program_instead_of_answering() {
    must_stop(NOT_BUILT);
}
