//! What is not built must stop the program, not answer: the language, and the parts of the library that have no
//! file of their own here. A part with a file keeps its own list there.
use super::*;

/// What the library does not have yet. Each of these runs in the fork; here each one must stop as unsupported and
/// never print an answer, because any answer would be the wrong one.
const NOT_BUILT: &[&str] = &[
    // The fork's list has the entry points of its own shell in it, which are not the program's business.
    "print(Object.getOwnPropertyNames(globalThis).length);",
    "print(typeof Object.getOwnPropertyDescriptors(globalThis));",
    "print(typeof globalThis.eval);",
    "print('eval' in globalThis && typeof globalThis.eval);",
    "print(typeof Object.getOwnPropertyDescriptors(globalThis).eval.value);",
    "Object.defineProperty(globalThis, 'eval', {value: 1}); print(globalThis.eval);",
    // Sealing and freezing change every property, the ones that are not there yet too.
    "'use strict'; Object.freeze(globalThis); try { globalThis.eval = 1; print('assigned'); } catch (e) { print('threw'); }",
    "Object.freeze(globalThis); var a = Object.create(globalThis); a.eval = 1; print(a.eval);",
    "print(typeof console.context);",
    // Found by review: each of these answered, and not as Chrome does.
    "try { print((function () { return arguments.length; }).apply(null, new Array(70000))); } catch (e) { print(e.name); }",
    "function f() { 'use strict'; return arguments; } var a = f(1); try { a.callee = 1; print('assigned'); } catch (e) { print('threw'); }",
];

#[test]
fn what_the_library_lacks_stops_the_program_instead_of_answering() {
    must_stop(NOT_BUILT);
}
