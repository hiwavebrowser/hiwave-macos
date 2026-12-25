//! Function names and `new.target`.
use super::*;

/// The `name` of a function made by a literal's method, accessor or property. Chrome for Testing 148.0.7778.216
/// answers all eight the same.
const FUNCTION_NAMES: &[&str] = &[
    "var o = { get x() { return 1; }, set x(v) {}, m() {}, ['c' + 1]() {}, get ['d' + 1]() { return 1; }, f: function () {}, g: function named() {}, a: () => 1, 5() {}, 'q r'() {} }; var d = Object.getOwnPropertyDescriptor(o, 'x'); print(d.get.name, '|', d.set.name, '|', o.m.name, '|', o.c1.name, '|', Object.getOwnPropertyDescriptor(o, 'd1').get.name, '|', o.f.name, '|', o.g.name, '|', o.a.name, '|', o[5].name, '|', o['q r'].name);",
    "var f = function () {}; var g = () => 1; let h = function () {}; const i = function inner() {}; var j; j = function () {}; var k = (function () {}); var l = [function () {}][0]; print(f.name, '|', g.name, '|', h.name, '|', i.name, '|', j.name, '|', k.name, '|', l.name === '');",
    "var o = {}; o.p = function () {}; o['q'] = function () {}; var a; a ||= function () {}; var b = null; b ??= () => 1; print(o.p.name === '', o.q.name === '', a.name, b.name);",
    "var k = 'key'; var o = { [k]: function () {}, [k + 2]: () => 1 }; print(o.key.name, o.key2.name);",
    "var s = 'k'; var o = { [s]() {}, get [s + 1]() { return 1; }, set [s + 1](v) {}, [s + 2]: function () {}, [s + 3]: () => 1, [s + 4]: function own() {}, [s + 5]: (function () {}), 1.5() {}, [7]: function () {}, ['']: function () {}, get ''() { return 1; } }; var d = Object.getOwnPropertyDescriptor(o, 'k1'); var e = Object.getOwnPropertyDescriptor(o, ''); print([o.k.name, d.get.name, d.set.name, o.k2.name, o.k3.name, o.k4.name, o.k5.name, o[1.5].name, o[7].name, e.get.name].join('|'));",
    "var o = { get a() { return 1; }, set b(v) {} }; var g = Object.getOwnPropertyDescriptor(o, 'a').get; var s = Object.getOwnPropertyDescriptor(o, 'b').set; var d = Object.getOwnPropertyDescriptor(g, 'name'); print(g.name, s.name, d.writable, d.enumerable, d.configurable, g.length, s.length, Object.getOwnPropertyNames(g).join(' '), typeof g.prototype);",
    "var n = 0; var o = { [(n++, 'a')]: function () { return n; }, [{toString: function () { n += 10; return 'b'; }}]: function () {} }; print(o.a.name, o.b.name, n, o.a());",
    "var f = function () {}; var o = { [1 + 1]: f, x: f }; print(f.name, o[2].name);",
    // A name given when the code runs can be configured and nothing else. (Found by a deliberate breakage.)
    "var k = 'a'; var o = { [k]: function () {}, [k + 'b']: () => 1, get [k + 'c']() { return 1; } }; var d = Object.getOwnPropertyDescriptor(o.a, 'name'); print(d.value, d.writable, d.enumerable, d.configurable); for (var n in o.ab) print('listed', n); print(Object.keys(o.ab).length, Object.getOwnPropertyNames(o.ab).join()); o.ab.name = 'other'; print(o.ab.name); d = Object.getOwnPropertyDescriptor(Object.getOwnPropertyDescriptor(o, 'ac').get, 'name'); print(d.value, d.writable, d.enumerable, d.configurable);",
    "var k = 'm'; class A { static [k]() {} [k + 'n']() {} static [k + 'f'] = function () {}; } var d = Object.getOwnPropertyDescriptor(A.m, 'name'); print(d.value, d.writable, d.enumerable, d.configurable); d = Object.getOwnPropertyDescriptor(A.prototype.mn, 'name'); print(d.value, d.writable, d.enumerable, d.configurable); d = Object.getOwnPropertyDescriptor(A.mf, 'name'); print(d.value, d.writable, d.enumerable, d.configurable); var B = { [k]: class {} }[k]; d = Object.getOwnPropertyDescriptor(B, 'name'); print(d.value, d.writable, d.enumerable, d.configurable, Object.keys(B).length);",
];

#[test]
fn a_function_in_a_literal_is_named_as_chrome_names_it() {
    as_chrome("FUNCTION_NAMES", FUNCTION_NAMES.iter().map(|p| (*p).to_owned()).collect());
}

/// `new.target`: in a function called and constructed, in arrow functions inside it, in default parameters, through
/// a bound function and through native code that constructs. Chrome for Testing 148.0.7778.216 answers all of
/// these as the fork does.
const NEW_TARGET: &[&str] = &[
    "function F() { this.t = new.target; } var a = new F(); var b = {}; F.call(b); print(a.t === F, b.t, typeof a.t, a.t.name, a.t.prototype === Object.getPrototypeOf(a));",
    "function F() { return typeof new.target; } print(F(), F.call(1), F.apply(null, []), typeof new F());",
    "function F() { var arrow = () => new.target; return arrow(); } print(F(), new F() === F, (function () { return (() => (() => new.target)())(); })());",
    "function F() { this.inner = (function () { return new.target; })(); this.outer = new.target === F; } var o = new F(); print(o.inner, o.outer);",
    "function F(a = new.target, b = (() => new.target)()) { this.a = a; this.b = b; } var o = new F(); var p = {}; F.call(p); print(o.a === F, o.b === F, p.a, p.b);",
    "function F(a, b) { return [new.target === F, arguments.length, a, b, typeof arguments]; } print(new F(1, 2).join(), F(1).join());",
    "function F() { this.t = new.target; } var B = F.bind(null); var o = new B(); print(o.t === F, o.t === B, o instanceof F, o instanceof B); var BB = B.bind(1, 2); print(new BB().t === F);",
    "function F() { if (!new.target) return new F(); this.made = true; } print(F().made, new F().made, F() instanceof F);",
    "function F() { this.t = new.target; } var made = Array.of.call(F, 1, 2); print(made.t === F, made.length, made[0], made[1], made instanceof F);",
    "function Outer() { function Inner() { return new.target; } this.a = Inner(); this.b = new Inner() instanceof Inner; this.c = (() => new.target === Outer)(); } var o = new Outer(); print(o.a, o.b, o.c);",
    "var o = { m() { return new.target; }, get g() { return new.target; }, f: function () { return new.target; } }; print(o.m(), o.g, o.f(), new o.f() instanceof o.f); try { new o.m(); } catch (e) { print(e.name); }",
    "function F() { 'use strict'; var t = new.target; t = 5; return [t, new.target === F]; } print(new F().join(), F().join());",
    "function F() { var x = new.target; try { throw 1; } catch (e) { return (function () { return [x === F, new.target === undefined]; })(); } finally { x = null; } } print(new F().join(), F().join());",
    "function F() { this.n = 0; for (var i = 0; i < 3; i++) { if (new.target) this.n++; } var g = function () { return [].map.call([1, 2], () => new.target); }; this.inner = g(); } var o = new F(); print(o.n, o.inner.join('|') === '|');",
];

#[test]
fn new_target_answers_as_chrome_does() {
    as_chrome("NEW_TARGET", NEW_TARGET.iter().map(|p| (*p).to_owned()).collect());
}
