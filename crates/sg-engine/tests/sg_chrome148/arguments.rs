//! The arguments object and parameters.
use super::*;

/// The `arguments` object: what it is, when it shares its elements with the parameters, and what the name means.
const ARGUMENTS: &[&str] = &[
    // What it is.
    "function f(a, b) { return arguments.length + ':' + arguments[0] + ':' + arguments[1] + ':' + arguments[2]; } print(f(), f(1), f(1, 2), f(1, 2, 3), f.length);",
    "function f() { return arguments; } var a = f(1, 2); print(typeof a, Object.prototype.toString.call(a), '' + a, Object.getPrototypeOf(a) === Object.prototype, Array.isArray(a), a.constructor === Object);",
    "function f(x) { return arguments; } var a = f(7, 8); print(Object.getOwnPropertyNames(a), Object.keys(a)); ['0', '1', 'length', 'callee'].forEach(function (k) { var d = Object.getOwnPropertyDescriptor(a, k); print(k, d.value === f ? 'f' : d.value, d.writable, d.enumerable, d.configurable, 'get' in d); });",
    "function f(a) { return arguments.hasOwnProperty('0') + ':' + (1 in arguments) + ':' + ('length' in arguments) + ':' + arguments.propertyIsEnumerable('length') + ':' + arguments.propertyIsEnumerable('0') + ':' + arguments.propertyIsEnumerable('callee'); } print(f(1), f());",
    "function f(a) { return arguments.length + ':' + arguments[9] + ':' + arguments['3'] + ':' + a; } print(f(0, 1, 2, 3, 4, 5, 6, 7, 8, 9));",
    "function f() { function g() { return arguments.length; } return arguments.length + ':' + g(1, 2, 3); } print(f(1));",
    "var o = {m(a) { return arguments.length; }, get g() { return arguments.length; }, set s(v) { print(arguments.length, arguments[0]); }}; print(o.m(1, 2), o.g); o.s = 5; function C() { this.n = arguments.length; } print(new C(1, 2, 3).n);",
    "print((function (n) { return n < 2 ? 1 : n * arguments.callee(n - 1); })(5));",
    "function f() { return Array.prototype.slice.call(arguments, 1) + '|' + Array.prototype.join.call(arguments, '-') + '|' + Array.prototype.map.call(arguments, function (v) { return v * 2; }); } print(f(1, 2, 3));",
    "function f() { arguments.length = 1; var a = Array.prototype.slice.call(arguments); delete arguments.length; return a.length + ':' + arguments.length + ':' + arguments[1] + ':' + Object.getOwnPropertyNames(arguments); } print(f(4, 5));",
    "function f() { arguments[5] = 1; arguments.x = 2; return arguments.length + ':' + Object.keys(arguments) + ':' + Object.getOwnPropertyNames(arguments); } print(f(1));",
    // Strict code, and parameters that are not plain names: nothing is shared, and `callee` throws.
    "function f(a) { 'use strict'; a = 2; var x = arguments[0]; arguments[0] = 3; return x + ':' + a + ':' + arguments[0]; } print(f(1));",
    "function f(a, b = 5) { a = 2; arguments[0] = 9; return a + ':' + arguments[0] + ':' + arguments.length + ':' + b; } print(f(1), f(1, 2));",
    "'use strict'; function f(a) { arguments[0] = 2; return a; } print(f(1)); var g = function () { return arguments.length; }; print(g(1, 2));",
    // Sloppy code with plain parameters: an argument and its parameter are one variable, both ways.
    "function f(a, b) { a = 10; print(arguments[0], arguments[1], arguments.length); arguments[1] = 20; print(a, b); arguments[2] = 30; print(arguments[2], arguments.length); return arguments; } var r = f(1); print(r[0], r[1], r.length); f(1, 2, 3);",
    "function f(a) { a = 3; var d = Object.getOwnPropertyDescriptor(arguments, '0'); return d.value + ':' + d.writable + ':' + d.enumerable + ':' + d.configurable; } print(f(1));",
    "function f(a, b) { a = 'x'; return Object.values(arguments) + '|' + Object.assign({}, arguments)[0] + '|' + Object.entries(arguments)[0][1] + '|' + Array.prototype.slice.call(arguments); } print(f(1, 2));",
    "function f(a, a) { a = 5; var x = arguments[0] + ':' + arguments[1]; arguments[0] = 8; arguments[1] = 9; return x + ':' + a; } print(f(1, 2), f(1));",
    "function f(a) { return [arguments, function () { return a; }, function (v) { a = v; }]; } var t = f(1); t[0][0] = 2; print(t[1]()); t[2](3); print(t[0][0]); var u = f(7); print(u[0][0], t[0][0]);",
    "function f(a) { a++; ++arguments[0]; a += 1; arguments[0] *= 2; return a + ':' + arguments[0]; } print(f(1));",
    "function f(a) { var o = Object.create(arguments); o[0] = 5; return a + ':' + arguments[0] + ':' + o[0] + ':' + o.hasOwnProperty('0'); } print(f(1));",
    "function f(a, b) { var g = function (x) { x[0] = 'p'; x[1] = 'q'; }; g(arguments); return a + ':' + b; } print(f(1), f(1, 2));",
    "function f(a) { var a; return arguments[0] + ':' + a; } print(f(1)); function g(a) { var a = 2; return arguments[0]; } print(g(1)); function h(a) { function a() {} return typeof arguments[0]; } print(h(1));",
    // What ends the sharing.
    "function f(a) { delete arguments[0]; a = 2; var x = arguments[0]; arguments[0] = 5; return a + ':' + x + ':' + arguments[0] + ':' + ('0' in arguments); } print(f(1));",
    "function f(a) { Object.defineProperty(arguments, '0', {value: 7}); var x = a; a = 8; return x + ':' + arguments[0]; } print(f(1));",
    "function f(a) { a = 5; Object.defineProperty(arguments, '0', {writable: false}); a = 6; var d = Object.getOwnPropertyDescriptor(arguments, '0'); arguments[0] = 7; return d.value + ':' + d.writable + ':' + a + ':' + arguments[0]; } print(f(1));",
    "function f(a) { Object.defineProperty(arguments, '0', {value: 9, writable: false}); var x = a; a = 1; return x + ':' + arguments[0]; } print(f(1));",
    "function f(a) { Object.defineProperty(arguments, '0', {get: function () { return 'g'; }, configurable: true}); a = 3; return arguments[0] + ':' + a; } print(f(1));",
    "function f(a) { Object.defineProperty(arguments, '0', {enumerable: false}); a = 4; arguments[0] = arguments[0] + 1; return arguments[0] + ':' + a + ':' + Object.keys(arguments).length; } print(f(1));",
    "function f(a) { Object.defineProperty(arguments, '0', {configurable: false}); a = 4; print(delete arguments[0], arguments[0]); arguments[0] = 6; return a; } print(f(1));",
    "function f(a) { Object.freeze(arguments); a = 2; arguments[0] = 3; return arguments[0] + ':' + a + ':' + Object.isFrozen(arguments); } print(f(1));",
    "function f(a) { Object.seal(arguments); a = 2; var x = arguments[0]; arguments[0] = 3; return x + ':' + a + ':' + Object.isSealed(arguments) + ':' + Object.isFrozen(arguments); } print(f(1));",
    "function f(a) { Object.preventExtensions(arguments); arguments[1] = 1; a = 2; return arguments[0] + ':' + arguments[1] + ':' + Object.isExtensible(arguments); } print(f(1));",
    "function f() { var s = Object.isSealed(arguments); delete arguments.length; delete arguments.callee; Object.preventExtensions(arguments); return s + ':' + Object.isSealed(arguments) + ':' + Object.isFrozen(arguments) + ':' + Object.getOwnPropertyNames(arguments).length; } print(f());",
    "function f() { 'use strict'; delete arguments.length; Object.preventExtensions(arguments); var s = Object.isSealed(arguments); Object.freeze(arguments); return s + ':' + Object.isFrozen(arguments); } print(f());",
    // The name.
    "function f() { var g = () => arguments[0] + arguments.length; return g(9, 9, 9); } print(f(1, 2)); var h = function () { return (() => () => arguments.length)()(); }; print(h(1, 2, 3));",
    "function f() { var arguments; return typeof arguments + arguments.length; } print(f(1, 2)); function g() { var arguments = 5; return arguments; } print(g(1)); function h(arguments) { return arguments; } print(h(3));",
    "function f() { function arguments() {} return typeof arguments; } print(f()); function g() { try { arguments; } catch (e) { return e.name; } let arguments = 1; } print(g()); function h() { arguments = 1; return arguments; } print(h(5));",
    "function h(a = arguments.length) { function arguments() {} return a + ':' + typeof arguments; } print(h(1, 2), h()); function k(a = 1) { return arguments.length + ':' + typeof arguments; } print(k(5, 6));",
    "try { arguments; } catch (e) { print(e.name); } print(typeof arguments); var k = () => typeof arguments; print(k());",
    "function f() { return function () { return arguments[0]; }; } print(f(1)(2)); function g(a) { arguments[0] = 2; return function () { return a; }; } print(g(1)());",
    "function f(a) { 'use strict'; return () => { a = 5; return arguments[0]; }; } print(f(1)()); function g(a) { return () => { a = 5; return arguments[0]; }; } print(g(1)());",
    // Through the library, and through other syntax.
    "print((function arguments() { return typeof arguments + arguments.length; })(1));",
    "var f = function g(a) { g = 1; arguments[0] = 2; return a + typeof g; }; print(f(1));",
    "function g(a, b) { return a + b; } function f() { return g.apply(null, arguments) + ':' + g.call.apply(g, arguments); } print(f(1, 2));",
    "function f() { var s = 0; for (var i = 0; i < arguments.length; i++) s += arguments[i]; return s; } print(f(1, 2, 3), f());",
    "function f(a) { Object.defineProperty(arguments, '0', {get: function () { return 9; }, configurable: true}); Object.defineProperty(arguments, '0', {value: 1, writable: true}); a = 5; arguments[0] = 6; return a + ':' + arguments[0]; } print(f(1));",
    "function f(a) { Object.defineProperty(arguments, '0', {writable: false}); try { (function () { 'use strict'; })(); arguments[0] = 2; } catch (e) { return e.name; } return a + ':' + arguments[0]; } print(f(1));",
    "function f(a) { Array.prototype.reverse.call(arguments); return a + ':' + arguments[0] + ':' + arguments[1]; } print(f(1, 2));",
    "function f(a, b) { Array.prototype.push.call(arguments, 9); return arguments.length + ':' + arguments[2] + ':' + b; } print(f(1, 2), f(1));",
    "function f(a) { Object.assign(arguments, {0: 'x', length: 5}); return a + ':' + arguments.length; } print(f(1));",
    "function f(a) { Object.defineProperties(arguments, {0: {value: 7}, 1: {value: 8, configurable: true}}); return a + ':' + arguments[1] + ':' + arguments.length; } print(f(1));",
    "var o = {get g() { return arguments.length + typeof arguments.callee; }}; print(o.g);",
    "function f(a) { arguments[0] = arguments; return a === arguments; } print(f(1));",
    "function C(a) { arguments[0] = 5; this.a = a; this.n = arguments.length; } var c = new C(1, 2); print(c.a, c.n);",
    "function f(a) { return [a, arguments[0]]; } print(f.call(null, 1), f.apply(null, [2]), f.bind(null, 3)());",
    "function f(a) { try { throw 1; } catch (arguments) { return typeof arguments + a; } } print(f(2));",
    "function f(a) { try { throw 1; } catch (e) { arguments[0] = e; } return a; } print(f(2));",
    "function f(a) { for (var i = 0; i < 3; i++) { arguments[0] += i; } return a; } print(f(10));",
    // Three deliberate breakages got past the programs above: an arrow function given an object of its own, a
    // definition that fails and changes the parameter all the same, and an element created by the library
    // (`Array.of` into the object) that does not reach the parameter.
    "var f = (a = 1) => { var arguments; return typeof arguments; }; print(f()); var g = (a = 1) => { var arguments = 5; return arguments; }; print(g()); function h() { return ((a = 1) => { var arguments; return typeof arguments; })(); } print(h(1, 2));",
    "function f(a) { Object.defineProperty(arguments, '0', {configurable: false}); try { Object.defineProperty(arguments, '0', {enumerable: false, value: 9}); } catch (e) { print(e.name); } return a + ':' + arguments[0]; } print(f(1));",
    "function f(a) { 'use strict'; Object.freeze(arguments); return Object.isFrozen(arguments); } function g(a) { Object.defineProperty(arguments, '0', {configurable: false}); try { Object.defineProperty(arguments, '0', {get: function () { return 3; }}); } catch (e) { print(e.name); } a = 7; return a + ':' + arguments[0]; } print(f(1), g(1));",
    "function f(a, b) { var args = arguments; Array.of.call(function () { return args; }, 9); return a + ':' + b + ':' + arguments[0] + ':' + arguments.length; } print(f(1, 2));",
    "function f(a) { var args = arguments; Object.defineProperty(args, '0', {configurable: false}); try { Array.of.call(function () { return args; }, 9, 8); } catch (e) { print(e.name); } return a + ':' + arguments[0] + ':' + arguments[1]; } print(f(1));",
    "function f() { var d = Object.getOwnPropertyDescriptors(arguments); return Object.keys(d) + ':' + d.length.value; } print(f(1));",
];

#[test]
fn the_arguments_object_answers_as_chrome_does() {
    as_chrome("ARGUMENTS", ARGUMENTS.iter().map(|p| (*p).to_owned()).collect());
}

/// The fork is wrong here too (a `ReferenceError`, a `TypeError`, `undefined`), so the pin is what Chrome for Testing
/// 148.0.7778.216 printed: beside default expressions a body `var arguments` is a new variable that starts as the
/// arguments object.
#[test]
fn a_var_named_arguments_beside_a_default_answers_as_v8_does() {
    let got = on_script_thread(|| {
        let source = "function f(a = arguments.length) { var arguments = 7; return a + ':' + arguments; } print(f(), f(undefined, 1)); \
            function g(a = 1) { var arguments; return arguments.length; } print(g(5, 6)); \
            function m(a = 1) { var b = arguments; var arguments; return typeof b + typeof arguments + (b === arguments); } print(m());";
        SgEngine::new().try_run(source).map(|o| o.render())
    });
    assert_eq!(got.as_deref(), Ok("0:7 2:7\n2\nobjectobjecttrue\n# ok\n"));
}

/// The fork is wrong here (it throws a `ReferenceError`), so V8's answer is the pin: a body `var` named as a parameter
/// is a new binding that starts with the parameter's value when there are default expressions.
#[test]
fn a_var_named_as_a_parameter_beside_a_default_answers_as_v8_does() {
    let got = on_script_thread(|| {
        let source = "function f(a = 1) { var a; var g = () => a; a = 5; return g(); } print(f(), f(3)); \
            function h(a, g = () => a) { var a = 9; return g() + ',' + a; } print(h(2));";
        SgEngine::new().try_run(source).map(|o| o.render())
    });
    assert_eq!(got.as_deref(), Ok("5 5\n2,9\n# ok\n"));
}
