//! The order of names: an object's own and the global object's.
use super::*;

/// A program that lists the names of the global object, which in Chrome is a window with hundreds of its own. `S_`
/// is every global of the language and `print`, and `F_` keeps those of a list and the program's own names, which
/// are all shorter than three letters.
macro_rules! listing {
    ($program:literal) => {
        concat!(
            "var S_ = ['Object', 'Function', 'Array', 'Number', 'parseFloat', 'parseInt', 'Infinity', 'NaN', 'undefined', 'Boolean', 'String', 'Symbol', 'Date', 'Promise', 'RegExp', 'Error', 'AggregateError', 'EvalError', 'RangeError', 'ReferenceError', 'SyntaxError', 'TypeError', 'URIError', 'globalThis', 'JSON', 'Math', 'Intl', 'ArrayBuffer', 'Atomics', 'Uint8Array', 'Int8Array', 'Uint16Array', 'Int16Array', 'Uint32Array', 'Int32Array', 'BigUint64Array', 'BigInt64Array', 'Uint8ClampedArray', 'Float32Array', 'Float64Array', 'DataView', 'Map', 'BigInt', 'Set', 'Iterator', 'WeakMap', 'WeakSet', 'Proxy', 'Reflect', 'FinalizationRegistry', 'WeakRef', 'decodeURI', 'decodeURIComponent', 'encodeURI', 'encodeURIComponent', 'escape', 'unescape', 'eval', 'isFinite', 'isNaN', 'console', 'Temporal', 'SuppressedError', 'DisposableStack', 'AsyncDisposableStack', 'Float16Array', 'WebAssembly', 'print']; function F_(a) { var r = []; for (var n = 0; n < a.length; n++) if (a[n].length < 3 || S_.indexOf(a[n]) >= 0) r.push(a[n]); return r; } ",
            $program
        )
    };
}

/// The order an object's properties come in: every built-in object's own names, the global object's (the built-in
/// globals, then `print`, then the program's functions and `var`s as written), and what `for-in` and `Object.keys`
/// make of a built-in property turned enumerable. The order is V8's: a function's `length` and `name` come first,
/// and a prototype's `constructor` before its methods.
const NAMES: &[&str] = &[
    "print(Object.getOwnPropertyNames(Object).join(' '));",
    "print(Object.getOwnPropertyNames(Object.prototype).join(' '));",
    "print(Object.getOwnPropertyNames(Function).join(' '));",
    "print(Object.getOwnPropertyNames(Function.prototype).join(' '));",
    "print(Object.getOwnPropertyNames(Array).join(' '));",
    "print(Object.getOwnPropertyNames(Array.prototype).join(' '));",
    "print(Object.getOwnPropertyNames(Error.prototype).join(' '));",
    "print(Object.getOwnPropertyNames(TypeError).join(' '));",
    "print(Object.getOwnPropertyNames(TypeError.prototype).join(' '));",
    "print(Object.getOwnPropertyNames(RangeError.prototype).join(' '));",
    "print(Object.getOwnPropertyNames(Math).join(' '));",
    "print(Object.getOwnPropertyNames(Boolean).join(' '));",
    "print(Object.getOwnPropertyNames(Boolean.prototype).join(' '));",
    "print(Object.getOwnPropertyNames(Object.getPrototypeOf('')).join(' '));",
    "print(Object.getOwnPropertyNames(Object.getPrototypeOf(0)).join(' '));",
    "print(Object.getOwnPropertyNames((function(){return arguments})(1,2)).join(' '));",
    "print(Object.getOwnPropertyNames((function(a){})).join(' '));",
    "print(Object.getOwnPropertyNames((function(a){'use strict'})).join(' '));",
    "print(Object.getOwnPropertyNames((() => 1)).join(' '));",
    "print(Object.getOwnPropertyNames([1,2]).join(' '));",
    "print(Object.getOwnPropertyNames(Object.keys).join(' '));",
    "print(Object.getOwnPropertyNames(Math.max).join(' '));",
    "print(Object.getOwnPropertyNames(Object.getOwnPropertyDescriptor(Object.prototype, '__proto__').get).join(' '));",
    "print(Object.getOwnPropertyNames(Function.prototype.bind.call(function f(a, b) {}, 1)).join(' '));",
    "print(Object.getOwnPropertyNames(Object('ab')).join(' '));",
    "print(Object.getOwnPropertyNames(Object(1)).join(' '));",
    "print(Object.getOwnPropertyNames(Object(true)).join(' '));",
    listing!("var r = []; for (var k in globalThis) r.push(k); print(F_(r).join(' ')); print(F_(Object.keys(globalThis)).join(' ')); var d = Object.getOwnPropertyDescriptor(globalThis, 'print'); print(d.writable, d.enumerable, d.configurable, typeof d.value);"),
    listing!("var nm = ['URIError', 'Boolean', 'TypeError', 'Array', 'Error', 'Math', 'Object', 'globalThis', 'EvalError', 'Function', 'RangeError', 'SyntaxError', 'ReferenceError']; for (var i = 0; i < nm.length; i++) Object.defineProperty(globalThis, nm[i], {enumerable: true}); var r = []; for (var k in globalThis) r.push(k); print(F_(r).join(' ')); print(F_(Object.keys(globalThis)).join(' '));"),
    listing!("var A = Array; delete globalThis.Array; delete globalThis.Math; globalThis.Array = A; Object.defineProperty(globalThis, 'Object', {enumerable: true}); var x = 1; Math = 2; print(F_(Object.keys(globalThis)).join(' '));"),
    "var seen = []; Object.defineProperty(Array.prototype, 'toString', {enumerable: true}); Object.defineProperty(Array.prototype, 'unshift', {enumerable: true}); Object.defineProperty(Array.prototype, 'at', {enumerable: true}); Object.defineProperty(Object.prototype, 'isPrototypeOf', {enumerable: true}); Object.defineProperty(Object.prototype, 'toString', {enumerable: true}); Object.defineProperty(Object.prototype, 'constructor', {enumerable: true}); Object.defineProperty(Object.prototype, 'hasOwnProperty', {enumerable: true}); for (var k in []) seen.push(k); print(seen.join(' ')); Object.defineProperty(Function.prototype, 'name', {enumerable: true}); Object.defineProperty(Function.prototype, 'call', {enumerable: true}); Object.defineProperty(Object, 'keys', {enumerable: true}); Object.defineProperty(Object, 'name', {enumerable: true}); Object.defineProperty(Object, 'assign', {enumerable: true}); seen = []; for (var k in Object) seen.push(k); print(seen.join(' '));",
    listing!("var b = 1; function g() {} var a; function e() {} var g; if (a) { var z; } for (var i = 0, j; i < 1; i++) { var y; } try { var t; } catch (x) { var c; } function e() { return 2; } var a, b; print(F_(Object.keys(globalThis)).join(' '));"),
    listing!("c2 = 1; var c1; this.c0 = 2; var c3 = 3; function c4() {} print(F_(Object.keys(globalThis)).join(' ')); delete globalThis.c2; c2 = 1; print(F_(Object.keys(globalThis)).join(' '));"),
    // The built-in objects whole, and every kind of function and of array.
    "print(Object.getOwnPropertyNames(Object)); print(Object.getOwnPropertyNames(Object.prototype)); print(Object.getOwnPropertyNames(Function)); print(Object.getOwnPropertyNames(Function.prototype)); print(Object.getOwnPropertyNames(Array)); print(Object.getOwnPropertyNames(Array.prototype)); print(Object.getOwnPropertyNames(Math)); print(Object.getOwnPropertyNames(Boolean), Object.getOwnPropertyNames(Boolean.prototype));",
    "var es = [Error, EvalError, RangeError, ReferenceError, SyntaxError, TypeError, URIError]; for (var i = 0; i < es.length; i++) print(Object.getOwnPropertyNames(es[i]), Object.getOwnPropertyNames(es[i].prototype));",
    "print(Object.getOwnPropertyNames(function () {})); print(Object.getOwnPropertyNames(function f(a, b) { 'use strict'; })); print(Object.getOwnPropertyNames(() => 1)); print(Object.getOwnPropertyNames(class { static x = 1; static m() {} })); print(Object.getOwnPropertyNames(function () {}.bind(null))); print(Object.getOwnPropertyNames({m() {}}.m)); print(Object.getOwnPropertyNames([1, 2])); print(Object.getOwnPropertyNames((function () { return arguments; })(1, 2))); print(Object.getOwnPropertyNames((function () { 'use strict'; return arguments; })(1)));",
];

#[test]
fn names_come_in_the_order_chrome_gives_them() {
    as_chrome("NAMES", NAMES.iter().map(|p| (*p).to_owned()).collect());
}

/// A program's `var`s and functions come onto the global object one at a time, in the order written; one that
/// cannot be declared leaves the earlier ones there.
const GLOBAL_ORDER: &[&str] = &[
    "var z1 = 1; function z2() {} z3 = 2; var s = []; for (var k in globalThis) if (k[0] === 'z') s.push(k); print(s);",
    "function zb() {} var za = 1; function zd() {} var zc; zf = 3; var s = []; for (var k in globalThis) if (k[0] === 'z') s.push(k); print(s);",
    "var s = []; for (var k in globalThis) if (k[0] === 'z') s.push(k + ':' + typeof globalThis[k]); print(s); var zb; function za() {} var zc; function zc() { return 1; } var zb = 2; function zc() { return 2; } var t = []; for (var k in globalThis) if (k[0] === 'z') t.push(k); print(t, zc());",
    "var zq; function NaN() {} var zr;",
    "function zq() {} var undefined; function zr() {} print(typeof zq, typeof zr, typeof undefined); var NaN; var Infinity; print(NaN, Infinity);",
    "Object.defineProperty(globalThis, 'zn', {value: 1, writable: false, enumerable: false, configurable: false}); function zs() {} function zn() {} var zt;",
    "zm = 1; var zk; function zm() {} var zj; var s = []; for (var k in globalThis) if (k[0] === 'z') s.push(k + ':' + typeof globalThis[k]); print(s); var d = Object.getOwnPropertyDescriptor(globalThis, 'zk'); print(d.writable, d.enumerable, d.configurable); d = Object.getOwnPropertyDescriptor(globalThis, 'zm'); print(d.value, d.writable, d.enumerable, d.configurable);",
    "var za = 1; if (true) { var zc = 2; } for (var zd = 0; zd < 1; zd++) { var ze; } try { var zg; } catch (e) { var zh; } finally { var zi; } function zf() { var zz; } switch (1) { case 1: var zj; } l: { var zk; } for (var zl in {}) { var zm; } while (false) { var zn; } do { var zo; } while (false); var s = []; for (var k in globalThis) if (k[0] === 'z') s.push(k); print(s);",
    // A function with the name of a global of the language keeps that global's place, built yet or not.
    listing!("var za = 1; function Map() {} var zb; function Math() {} Object.defineProperty(globalThis, 'Map', {enumerable: true}); Object.defineProperty(globalThis, 'Math', {enumerable: true}); print(F_(Object.keys(globalThis)).join(' ')); print(typeof Map, typeof Math);"),
];

#[test]
fn a_programs_globals_come_in_the_order_chrome_gives_them() {
    as_chrome("GLOBAL_ORDER", GLOBAL_ORDER.iter().map(|p| (*p).to_owned()).collect());
}
