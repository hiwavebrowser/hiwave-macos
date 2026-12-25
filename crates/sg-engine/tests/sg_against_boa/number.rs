//! `Number` and its prototype. The functions of the global object that read numbers are in `global`; the random
//! programs here ask them too.
use super::*;

/// What the programs here and in `global` print and catch with.
const HELP: &str = "function Z(v) { return v === 0 && 1 / v < 0 ? '-0' : v; } function N() { var r = []; for (var i = 0; i < arguments.length; i++) r.push(Z(arguments[i])); print(r.join(' ')); } function E(f) { try { print(Z(f())); } catch (e) { print(e.name + ': ' + e.message); } } function K(f) { try { print('none', f()); } catch (e) { print(e.name); } } function V(n, x) { return {valueOf: function () { log.push(n); return x; }}; } var log = [];";

pub(crate) fn with_help(programs: &[&str]) -> Vec<String> {
    programs.iter().map(|p| format!("{HELP}\n{p}")).collect()
}

/// These stop: there is no `Intl` for the first four and no BigInt for the last.
const MUST_STOP: &[&str] = &[
    "print((1234.5).toLocaleString());",
    "print(typeof Number.prototype.toLocaleString);",
    "print(Object.getOwnPropertyDescriptor(Number.prototype, 'toLocaleString').writable);",
    "print(new Number(1).toLocaleString('en-US'));",
    "print(Number(BigInt(5)));",
];

#[test]
fn what_number_lacks_stops_the_program() {
    must_stop(MUST_STOP);
}

/// `Number`: what it is, calls with and without `new`, conversions and their order, errors, and numbers read from text.
const NUMBER: &[&str] = &[
    // What it is: names, order, attributes.
    "print(Object.getOwnPropertyNames(Number).join(' ')); print(Object.getOwnPropertyNames(Number.prototype).join(' ')); print(Object.keys(Number).length, Object.keys(Number.prototype).length, Object.getOwnPropertySymbols(Number).length, Object.getOwnPropertySymbols(Number.prototype).length);",
    "var fs = ['isFinite', 'isInteger', 'isNaN', 'isSafeInteger', 'parseFloat', 'parseInt']; for (var i = 0; i < fs.length; i++) { var f = Number[fs[i]], d = Object.getOwnPropertyDescriptor(Number, fs[i]); print(fs[i], f.name, f.length, typeof f, typeof f.prototype, d.writable, d.enumerable, d.configurable, Object.getPrototypeOf(f) === Function.prototype, Object.getOwnPropertyNames(f).join(' ')); K(function () { return new f(1); }); }",
    "var fs = ['constructor', 'toExponential', 'toFixed', 'toPrecision', 'toString', 'valueOf']; for (var i = 0; i < fs.length; i++) { var f = Number.prototype[fs[i]], d = Object.getOwnPropertyDescriptor(Number.prototype, fs[i]); print(fs[i], f.name, f.length, typeof f, typeof f.prototype, d.writable, d.enumerable, d.configurable, Object.getPrototypeOf(f) === Function.prototype); if (i) K(function () { return new f(1); }); }",
    "var cs = ['MAX_VALUE', 'MIN_VALUE', 'NaN', 'NEGATIVE_INFINITY', 'POSITIVE_INFINITY', 'MAX_SAFE_INTEGER', 'MIN_SAFE_INTEGER', 'EPSILON']; for (var i = 0; i < cs.length; i++) { var d = Object.getOwnPropertyDescriptor(Number, cs[i]); print(cs[i], d.value, d.writable, d.enumerable, d.configurable); } Number.EPSILON = 1; print(Number.EPSILON, delete Number.EPSILON); (function () { 'use strict'; K(function () { Number.NaN = 1; }); K(function () { return delete Number.MAX_VALUE; }); })();",
    "print(Number.parseFloat === parseFloat, Number.parseInt === parseInt, Number.isNaN === isNaN, Number.isFinite === isFinite, Number.length, Number.name, typeof Number, Object.getPrototypeOf(Number) === Function.prototype, Object.getPrototypeOf(Number.prototype) === Object.prototype, Object.prototype.toString.call(Number.prototype), Object.getOwnPropertyNames(Number).length); var d = Object.getOwnPropertyDescriptor(Number, 'prototype'); print(d.writable, d.enumerable, d.configurable); d = Object.getOwnPropertyDescriptor(globalThis, 'Number'); print(d.writable, d.enumerable, d.configurable, d.value === Number); N(Number.prototype.valueOf(), Number.prototype.toString(), Number.prototype.toFixed(2), Number.prototype + 1); print(Object.isExtensible(Number.prototype), Number.prototype.constructor === Number);",
    // Called and with new.
    "N(Number(), Number(undefined), Number(null), Number(true), Number(false), Number(''), Number('  12  '), Number('x'), Number([]), Number([7]), Number([1, 2]), Number({}), Number(-0), Number('-0'), Number(NaN), Number(1, 2), Number(new Number(5)), Number(new Boolean(true)), Number(function () {})); var n = new Number(5); print(typeof n, typeof Number(5), n + 1, n == 5, n === 5, n.valueOf(), '' + n, n instanceof Number, Object.prototype.toString.call(n), Object.getOwnPropertyNames(n).length, Object.getPrototypeOf(n) === Number.prototype); N(new Number(), new Number(undefined), new Number('0x1f'), new Number(-0).valueOf(), 1 / new Number(-0));",
    "E(function () { return Number(Symbol('s')); }); E(function () { return new Number(Symbol()); }); E(function () { return Number({valueOf: function () { throw new RangeError('mine'); }}); }); E(function () { return Number(Object.create(null)); }); E(function () { return Number({valueOf: function () { return {}; }, toString: function () { return {}; }}); }); E(function () { return Number({valueOf: function () { return {}; }, toString: function () { return '0b11'; }}); }); E(function () { return Number({toString: function () { return '8'; }}); }); var o = {}; o[Symbol.toPrimitive] = function (h) { return h === 'number' ? 42 : -1; }; E(function () { return Number(o); }); E(function () { return new Number(o) + 0; }); o[Symbol.toPrimitive] = 1; K(function () { return Number(o); });",
    // A class of its own over it, and a call through call and apply.
    "class A extends Number { constructor(x) { super(x); this.y = 1; } twice() { return this * 2; } } var a = new A('21'); print(a.twice(), a.y, a instanceof A, a instanceof Number, a.toFixed(1), typeof a, Object.prototype.toString.call(a), Object.keys(a)); class B extends Number {} print(new B().valueOf(), new B(3) + 1, Object.getPrototypeOf(new B(1)) === B.prototype); print(typeof Number.call({}, 1), typeof Number.apply(new Number(1), ['2']), new (Number.bind(null, 9))().valueOf());",
    // this that is not a number: every method, every kind of value, and before the argument is looked at.
    "var fs = ['toExponential', 'toFixed', 'toPrecision', 'toString', 'valueOf']; var bad = ['1', true, null, undefined, {}, [1], Symbol('s'), Object.create(Number.prototype), Object.create(new Number(1)), new Boolean(true), function () {}, {valueOf: function () { log.push('no'); return 1; }}]; for (var i = 0; i < fs.length; i++) for (var j = 0; j < bad.length; j++) E(function () { return Number.prototype[fs[i]].call(bad[j], V('arg', 2)); }); print(log.length);",
    "var n = new Number(255.5); N(Number.prototype.toString.call(n, 16), Number.prototype.valueOf.call(n), Number.prototype.toFixed.call(n), Number.prototype.toPrecision.call(n, 2), Number.prototype.toExponential.call(n, 1), n.toString(2)); class S extends Number {} N(new S(7).toString(2), new S(7).toFixed(2)); n.valueOf = function () { return 1; }; n.toString = function () { return 'z'; }; N(n.toFixed(1), n + 1, '' + n); Number.prototype.valueOf = function () { return 'v'; }; N(new Number(3) + 1, new Number(3).toFixed(1)); Number.prototype.toString = function () { return 't'; }; N('' + new Number(3), '' + 3, (3).toString(), [3, 4].join());",
    // The argument is converted once, after this is checked and before the range is; NaN and the infinities.
    "N((1.25).toFixed(V('a', 1)), (1.25).toExponential(V('b', 1)), (1.25).toPrecision(V('c', 2)), (5).toString(V('d', 2)), NaN.toFixed(V('e', 1)), NaN.toExponential(V('f', 200)), NaN.toPrecision(V('g', 200)), NaN.toString(V('h', 3))); E(function () { return NaN.toFixed(V('i', 200)); }); E(function () { return NaN.toString(V('j', 99)); }); E(function () { return (1).toFixed({valueOf: function () { throw new TypeError('mine'); }}); }); E(function () { return Infinity.toPrecision({valueOf: function () { throw new TypeError('mine'); }}); }); E(function () { return NaN.toExponential({valueOf: function () { throw new TypeError('mine'); }}); }); print(log.join(''));",
    // Range errors.
    "var vs = [1, NaN, Infinity, -Infinity, 1e21, -0], as = [-1, 0, 1, 100, 101, NaN, Infinity, -Infinity, -0.9, 100.9, 0.9, 4294967296, 4294967297, -4294967295, 1e300]; for (var i = 0; i < vs.length; i++) { for (var j = 0; j < as.length; j++) { var r = []; for (var k = 0; k < 3; k++) { var t; try { t = vs[i][['toExponential', 'toFixed', 'toPrecision'][k]](as[j]); } catch (e) { t = e.name + ': ' + e.message; } r.push(t); } print(vs[i], as[j], r.join(' | ')); } }",
    "var as = [-1, 0, 1, 2, 36, 37, NaN, Infinity, -Infinity, 1.9, 2.9, 36.9, 4294967298, 4294967306, 1e300, null, true, '16', ' 0x10 ', 'x', '', [8], [], {}], vs = [255, NaN, Infinity, 0]; for (var i = 0; i < vs.length; i++) for (var j = 0; j < as.length; j++) E(function () { return vs[i].toString(as[j]); }); N((255).toString(undefined), (255).toString(), (255).toString(10), (255).toString(10.5)); E(function () { return (1).toString(Symbol()); }); E(function () { return (1).toFixed(Symbol()); });",
    // Arguments that are missing, undefined, null, strings, objects.
    "var as = [undefined, null, '', '2', ' 3 ', 'x', true, false, [], [2], {}, '0x5', 2.999, -0.5], fs = ['toExponential', 'toFixed', 'toPrecision']; for (var i = 0; i < fs.length; i++) { E(function () { return (1234.5678)[fs[i]](); }); for (var j = 0; j < as.length; j++) E(function () { return (1234.5678)[fs[i]](as[j]); }); }",
    // The four questions, which convert nothing.
    "var vs = [0, -0, 1, -1.5, 5e-324, 1e300, NaN, Infinity, -Infinity, 9007199254740991, 9007199254740992, -9007199254740991, -9007199254740992, 4503599627370495.5, 1e21, 2147483648, undefined, null, '1', 'x', true, {}, [], [1], new Number(1), new Number(NaN), Symbol('s'), {valueOf: function () { log.push('x'); return 1; }}], r; var fs = ['isFinite', 'isInteger', 'isNaN', 'isSafeInteger']; for (var i = 0; i < fs.length; i++) { r = []; for (var j = 0; j < vs.length; j++) r.push(Number[fs[i]](vs[j]) ? 1 : 0); print(fs[i], r.join(''), Number[fs[i]](), Number[fs[i]].call(null, 1)); } print(log.length);",
    // A number written in a string, as Number reads it.
    r#"var ss = ['0', '-0', '+0', '00', '010', '-010', '1.', '.1', '.', '-.5', '+.5e1', '1e3', '1E3', '1e+3', '1e-3', '1e', '1e+', 'e1', '1_000', '1__0', '_1', '1n', '1 2', '1,5', '0x10', '0X1F', '0x', '-0x10', '+0x10', '0x1.8', '0xg', '0b101', '0B2', '0b', '0o17', '0O8', '0o', '-0b1', 'Infinity', '-Infinity', '+Infinity', 'infinity', 'INFINITY', 'Infinityx', 'Inf', 'NaN', 'nan', '--1', '+-1', '- 1', '1-', '0.0000001', '1e1000', '-1e1000', '1e-1000', '-1e-1000', '1e99999999999', '1e-99999999999', '0e99999999999', '4.9e-324', '2.4703282292062327e-324', '2.4703282292062328e-324', '1.7976931348623157e308', '1.7976931348623158e308', '1.7976931348623159e308', '9007199254740993', '9007199254740993.0000000000000000000000000000001', '0.1e1', '123456789012345678901234567890', '\u0660', '1\u0000', '\u00001', '1.2.3', '1e1.5', '0.', '-.', '+', '-', '٣']; for (var i = 0; i < ss.length; i++) print(i, Z(Number(ss[i])), Z(+ss[i]));"#,
    // White space round it, and the characters that are not white space.
    r#"var ws = ['\t', '\n', '\u000b', '\f', '\r', ' ', '\u00a0', '\u1680', '\u2000', '\u200a', '\u2028', '\u2029', '\u202f', '\u205f', '\u3000', '\ufeff', '\u180e', '\u200b', '\u0085', '\u001c', '\u0000', '\u2060'], r = []; for (var i = 0; i < ws.length; i++) r.push(Number(ws[i] + '1' + ws[i]) + '/' + Number(ws[i]) + '/' + Number('1' + ws[i] + '1')); print(r.join(' '));"#,
    // Long digits in the other bases: rounded once, to even.
    "N(Number('0x20000000000001'), Number('0x20000000000002'), Number('0x20000000000003'), Number('0x200000000000010'), Number('0x200000000000011'), Number('0x200000000000030'), Number('0x2000000000000100000000000000000000'), Number('0x2000000000000100000000000000000001'), Number('0b100000000000000000000000000000000000000000000000000001'), Number('0b100000000000000000000000000000000000000000000000000011'), Number('0o400000000000000001'), Number('0o400000000000000003'), Number('0x1fffffffffffff8'), Number('0x00000000000000000000000000000000000001')); var h = '0x1'; for (var i = 0; i < 255; i++) h += '0'; N(Number(h), Number(h + '0'), Number(h + '00'), Number('0xfffffffffffff7' + '0000000000')); var f = '0xfffffffffffff'; for (i = 0; i < 243; i++) f += 'f'; N(Number(f)); f = '0xfffffffffffff8'; for (i = 0; i < 242; i++) f += '0'; N(Number(f)); f = '0xfffffffffffff7'; for (i = 0; i < 242; i++) f += 'f'; N(Number(f));",
    // Decimal strings longer than any number needs: the last digit decides.
    "var z = ''; for (var i = 0; i < 400; i++) z += '0'; N(Number('1' + z), Number('0.' + z + '1'), Number('1' + z + 'e-400'), Number('0.' + z + '1e401'), Number(z + '5'), Number('9007199254740993.' + z), Number('9007199254740993.' + z + '1'), Number('9007199254740992.99999999999999999999999999999999999999999999'), Number('2.22507385850720113605740979670913197593481954635164564e-308'), Number('2.2250738585072012e-308'), Number('6929495644600919.5'), Number('3.518437208883201171875e13'), Number('0.500000000000000166533453693773481063544750213623046875'), Number('1.00000000000000011102230246251565404236316680908203125'), Number('1.00000000000000011102230246251565404236316680908203124'), Number('1.00000000000000011102230246251565404236316680908203126'));",
    // Numbers as text without a radix: where the exponent starts, and the last digits.
    "N(1e21, 1e20, 123456789012345680000, 999999999999999900000, 1.5e21, 1e-6, 1e-7, 1.5e-7, 0.000001234, 1.7976931348623157e308, 5e-324, 2.2250738585072014e-308, 2.225073858507201e-308, 0.1 + 0.2, 100, 1.0, 0.5, -1.5, 1e23, 1.0000000000000002, 4.35, 0.000035, 9007199254740993, 9007199254740992, 4503599627370496.5, 4503599627370497.5, 1639358935785925.25, 5e-7, 123e-20, -1e-7, -1e21, 4294967295, 4294967296, 2147483648, -2147483648); var a = {}; a[1e21] = 1; a[1e-7] = 2; a[-0] = 3; a[1.50] = 4; print(Object.keys(a).join(' '), `${1e21} ${-0}`);",
];

#[test]
fn number_answers_as_chrome_does() {
    as_chrome("NUMBER", with_help(NUMBER));
}

/// `toFixed`, `toExponential` and `toPrecision`: halves, zeros, the ends of the range, every count of digits.
const NUMBER_DIGITS: &[&str] = &[
    // Halfway cases: what is stored decides, and an exact half goes away from zero.
    "N((0.5).toFixed(0), (1.5).toFixed(0), (2.5).toFixed(0), (-0.5).toFixed(0), (-1.5).toFixed(0), (-2.5).toFixed(0), (0.05).toFixed(1), (0.15).toFixed(1), (0.25).toFixed(1), (0.35).toFixed(1), (0.45).toFixed(1), (1.005).toFixed(2), (1.045).toFixed(2), (1.255).toFixed(2), (8.345).toFixed(2), (10.235).toFixed(2), (1.125).toFixed(2), (-1.125).toFixed(2), (0.000001).toFixed(7), (0.0000005).toFixed(6), (123.456).toFixed(2), (0.4999999999999999).toFixed(0), (0.49999999999999994).toFixed(0), (0.9).toFixed(0), (0.99).toFixed(1), (9.995).toFixed(2), (99.995).toFixed(2), (999.5).toFixed(0), (4503599627370496.5).toFixed(0), (4503599627370497.5).toFixed(0), (2251799813685248.25).toFixed(1), (2251799813685248.75).toFixed(1));",
    "N((0).toFixed(0), (0).toFixed(2), (-0).toFixed(2), (-0).toFixed(0), (-0.0001).toFixed(2), (-0.5).toFixed(0), (-0.4).toFixed(0), (-1e-10).toFixed(2), (1e-10).toFixed(2), (1e-7).toFixed(10), (1e-100).toFixed(100), (5e-324).toFixed(100), (-5e-324).toFixed(3), NaN.toFixed(2), Infinity.toFixed(2), (-Infinity).toFixed(2), (1e20).toFixed(2), (1e21).toFixed(2), (-1e21).toFixed(2), (999999999999999900000).toFixed(2), (999999999999999868928).toFixed(0), (1e300).toFixed(5), (1.7976931348623157e308).toFixed(0), (123456789012345680000).toFixed(1), (1000000000000000128).toFixed(0), (1000000000000000128).toFixed(1), (0.1).toFixed(20), (0.1).toFixed(100), (0.3).toFixed(55), (1 / 3).toFixed(60), (123.456).toFixed(50), (4294967296.5).toFixed(3), (4294967295.9999995).toFixed(6));",
    "N((0).toExponential(), (-0).toExponential(), (0).toExponential(2), (-0).toExponential(2), (1).toExponential(), (1).toExponential(0), (1.5).toExponential(0), (2.5).toExponential(0), (-2.5).toExponential(0), (25).toExponential(0), (35).toExponential(0), (125).toExponential(1), (12345).toExponential(3), (12355).toExponential(3), (0.00015).toExponential(0), (9.5).toExponential(0), (99.5).toExponential(1), (9.99).toExponential(1), (999999).toExponential(2), (5e-324).toExponential(), (5e-324).toExponential(0), (5e-324).toExponential(20), (5e-324).toExponential(100), (1.7976931348623157e308).toExponential(), (1.7976931348623157e308).toExponential(100), (1e21).toExponential(), (1e21).toExponential(5), (1e-7).toExponential(2), (123456).toExponential(), (0.1).toExponential(), (0.1).toExponential(30), (1639358935785925.25).toExponential(), NaN.toExponential(), Infinity.toExponential(3), (-Infinity).toExponential());",
    "N((0).toPrecision(), (0).toPrecision(1), (0).toPrecision(4), (-0).toPrecision(1), (-0).toPrecision(4), (1).toPrecision(1), (1.5).toPrecision(1), (2.5).toPrecision(1), (-2.5).toPrecision(1), (25).toPrecision(1), (35).toPrecision(1), (125).toPrecision(2), (1.25).toPrecision(2), (1.35).toPrecision(2), (9.5).toPrecision(1), (99.5).toPrecision(2), (0.95).toPrecision(1), (123456).toPrecision(2), (123456).toPrecision(5), (123456).toPrecision(6), (123456).toPrecision(7), (0.000001).toPrecision(1), (0.0000001).toPrecision(1), (0.000001234).toPrecision(2), (0.0000001234).toPrecision(2), (0.00000095).toPrecision(1), (0.00000099).toPrecision(1), (0.0000099).toPrecision(1), (1e21).toPrecision(3), (1e21).toPrecision(21), (1e21).toPrecision(22), (1e21).toPrecision(23), (1e20).toPrecision(21), (0.1).toPrecision(21), (0.1).toPrecision(100), (5e-324).toPrecision(1), (5e-324).toPrecision(100), (1.7976931348623157e308).toPrecision(100), (1000000000000000128).toPrecision(18), (1000000000000000128).toPrecision(19), (1000000000000000128).toPrecision(20), NaN.toPrecision(3), (-Infinity).toPrecision(3));",
    // Every count of digits, for a number with a long expansion, a small one and a large one.
    "var vs = [0.1, 123.456, 5e-324, 1.7976931348623157e308, 1 / 3, 2 / 3, 1e-7, 9.999999999999999e22, 0.000123456789, 4503599627370497.5, 2.2250738585072014e-308]; for (var i = 0; i < vs.length; i++) for (var d = 0; d <= 100; d += d < 25 ? 1 : 15) N(vs[i], d, vs[i].toFixed(d), vs[i].toExponential(d), d ? vs[i].toPrecision(d) : '');",
    // Powers of ten and what is next to them, where the count of whole digits changes.
    "var p = 1, eps = 2.220446049250313e-16; for (var i = 0; i < 23; i++) { var a = p * (1 - eps / 2), b = p * (1 + eps); N(a, p, b, a.toFixed(0), p.toFixed(1), b.toFixed(2), a.toPrecision(15), a.toPrecision(16), a.toPrecision(17), a.toPrecision(18), a.toExponential(14), a.toExponential(15), a.toExponential(16), b.toExponential(16), (-a).toPrecision(3)); p *= 10; } p = 1; for (i = 0; i < 12; i++) { p /= 10; N(p, p.toFixed(i), p.toFixed(i + 1), p.toFixed(i + 2), p.toPrecision(1), p.toPrecision(17), p.toPrecision(18), p.toExponential(0), p.toExponential(17), (5 * p).toFixed(i), (9.5 * p).toFixed(i)); }",
    // Subnormals and the ends of the range.
    "var vs = [5e-324, 1e-323, 1.5e-323, 2.5e-322, 1.234e-310, 2.225073858507201e-308, 2.2250738585072014e-308, 2.225073858507202e-308, 1.7976931348623155e308, 1.7976931348623157e308, 8.98846567431158e307]; for (var i = 0; i < vs.length; i++) N(vs[i], vs[i].toExponential(), vs[i].toExponential(3), vs[i].toExponential(17), vs[i].toExponential(40), vs[i].toPrecision(1), vs[i].toPrecision(17), vs[i].toPrecision(60), vs[i].toFixed(100));",
    // Money: the case programs have, every cent of a few hundred and the thousandths between.
    "var r = []; for (var i = 0; i < 1000; i += 7) r.push((i / 100).toFixed(2), (i / 1000).toFixed(2), (i * 1.1).toFixed(2), (i / 8).toFixed(2), (-i / 200).toFixed(2)); print(r.join(' '));",
    // Two-power fractions, where the half is exact at every place.
    "var p = 1; for (var i = 1; i < 30; i++) { p /= 2; N(p.toFixed(i - 1), (3 * p).toFixed(i - 1), (1 + p).toFixed(i - 1), (1023 + p).toFixed(i - 1), p.toExponential(i > 2 ? i >> 1 : 0), (1 + p).toPrecision(i), (1 - p).toPrecision(i), (7 - p).toFixed(i - 1)); }",
    // Two shortest texts equally near: the even last digit. The same digits in toExponential without an argument.
    "var vs = [1639358935785925.25, 1639358935785925.75, 1083308974420604.25, 1125899906842624.25, 1125899906842624.75, 2238832552010710.25, 2.98023223876953125e-8, 976143687954089.25, 976143687954088.75]; for (var i = 0; i < vs.length; i++) N(vs[i], -vs[i], vs[i].toExponential(), vs[i].toPrecision(16), vs[i].toPrecision(17), vs[i].toFixed(1), vs[i].toString(10));",
    // Every power of two, where the gap below is half the gap above.
    "var a = 1, b = 1, r = [], q = []; for (var i = 0; i < 1075; i++) { q.push(b); b /= 2; if (i < 1024) { r.push(a); a *= 2; } } print(r.join(' ')); print(q.join(' '));",
];

#[test]
fn the_digits_of_a_number_are_chromes() {
    as_chrome("NUMBER_DIGITS", with_help(NUMBER_DIGITS));
}

/// `toString` in every base: whole numbers, fractions, the ends of the range, carries.
const NUMBER_RADIX: &[&str] = &[
    // Whole numbers in every radix.
    "var vs = [0, 1, 2, 35, 36, 37, 255, 1295, 1296, 65535, 2147483647, 2147483648, 4294967295, 4294967296, 9007199254740991, -1, -255, -2147483648, -0]; for (var i = 0; i < vs.length; i++) { var r = []; for (var b = 2; b <= 36; b++) r.push(vs[i].toString(b)); print(r.join(' ')); }",
    // Fractions in every radix.
    "var vs = [0.5, 0.1, 0.25, 0.75, 1 / 3, 1.5, 3.14159, 0.001, 123.456, 255.255, 1e-7, 0.9999999999999999, 1.0000000000000002, 35.99999999999999, -0.1]; for (var i = 0; i < vs.length; i++) for (var b = 2; b <= 36; b++) print(vs[i], b, vs[i].toString(b));",
    // Numbers past the whole ones a double can tell apart.
    "var vs = [9007199254740992, 9007199254740994, 18014398509481988, 1e17, 123456789012345680000, 1e21, 1e22, 1e23, 1.5e30, 1e100]; for (var i = 0; i < vs.length; i++) for (var b = 2; b <= 36; b++) print(vs[i], b, vs[i].toString(b));",
    // The ends of the range.
    "var vs = [5e-324, 1e-323, 2.225073858507201e-308, 2.2250738585072014e-308, 1.7976931348623157e308, 1e-10, 1.1102230246251565e-16]; for (var i = 0; i < vs.length; i++) for (var b = 2; b <= 36; b += b < 5 ? 1 : 5) print(vs[i], b, vs[i].toString(b)); print((1.7976931348623157e308).toString(36), (5e-324).toString(36), (1.7976931348623157e308).toString(16), (1.7976931348623157e308).toString(32));",
    "N(NaN.toString(2), Infinity.toString(16), (-Infinity).toString(36), (-0).toString(2), (0).toString(36), (-0.5).toString(2), (-1.5).toString(3), (0.5).toString(3), (0.5).toString(5), (0.5).toString(7), (1e21).toString(10), (1e-7).toString(10), (0.000001).toString(16), (1e21).toString(16), (1e21).toString(36), (3735928559).toString(16), (-3735928559).toString(16), (0.1 + 0.2).toString(2), (4294967296.5).toString(2), (2147483647.75).toString(16));",
    // Carries: digits that round up through the point.
    "for (var b = 2; b <= 36; b++) { var p = 1; for (var i = 0; i < 3; i++) p *= b; N(b, (1 - 1.1102230246251565e-16).toString(b), (b - 4.440892098500626e-16 * (b < 4 ? 0.5 : 1)).toString(b), (p - 1 / p).toString(b), (1 / b).toString(b), (1 / p).toString(b), (p + 1 / b).toString(b), ((b - 1) / b).toString(b)); }",
];

#[test]
fn every_base_has_chromes_digits() {
    as_chrome("NUMBER_RADIX", with_help(NUMBER_RADIX));
}

/// Makes the values of the random programs, from a seed, so that no step of it rounds.
const VALUES: &str = "var P2 = [], M2 = []; (function () { var p = 1, m = 1; for (var i = 0; i < 1024; i++) { P2.push(p); p *= 2; } for (i = 0; i < 1075; i++) { M2.push(m); m /= 2; } })();
function U() { seed ^= seed << 13; seed ^= seed >>> 17; seed ^= seed << 5; return seed >>> 0; }
function R(n) { return U() % n; }
function scale(x, e) { return e < 0 ? x * M2[-e] : x * P2[e]; }
function M() { return (P2[20] + R(1048576)) * P2[32] + U(); }
function any() { var e = R(2046) - 1074, m = M(); if (e < -1022 + 0) return scale(R(2) ? U() : m, -1074); return e < 0 ? m * M2[52] * M2[-e] : m * M2[52] * P2[e]; }
function near(lo, hi) { return M() * M2[52] * (function (e) { return e < 0 ? M2[-e] : P2[e]; })(lo + R(hi - lo + 1)); }
function dec() { var d = 1; for (var k = R(8); k > 0; k--) d *= 10; return (R(4) ? R(1000000) : U()) / d; }
function half() { return (R(2) ? R(100000) : M()) * M2[R(12)]; }
function value() { var k = R(10), v = k < 2 ? any() : k < 5 ? near(-40, 80) : k < 8 ? dec() : half(); return R(4) ? v : -v; }
function many(n, f) { for (var i = 0; i < n; i += 10) { var r = []; for (var k = 0; k < 10; k++) r.push(f()); print(r.join(' ')); } }";

/// A seed and a program: 1,000 numbers each for `toFixed`, `toExponential`, `toPrecision`, `toString` with a base, a
/// number's own text, `parseInt` and `parseFloat`.
const NUMBER_RANDOM: &[(u32, &str)] = &[
    (11, "many(1000, function () { var x = value(), d = R(4) ? R(8) : R(101); return  x.toFixed(d); });"),
    (21, "many(1000, function () { var x = value(), d = R(4) ? R(18) : R(101); return  x.toExponential(d); });"),
    (31, "many(1000, function () { var x = value(), d = 1 + (R(4) ? R(18) : R(100)); return  x.toPrecision(d); });"),
    (41, "many(1000, function () { var x = R(3) ? near(-20, 60) : R(2) ? dec() : half(), b = 2 + R(35); return  x.toString(b); });"),
    (51, "many(1000, function () { var x = R(4) ? value() : (M() * 2 + R(2)) * M2[R(5)]; return  x; });"),
    (61, "var ds = '0123456789abcdefghijklmnopqrstuvwxyz'; many(1000, function () { var b = 2 + R(35), n = 1 + R(R(3) ? 12 : 40), s = ''; while (n--) s += ds[R(b)]; return  parseInt(s, b); });"),
    (71, "var ds = '0123456789abcdefghijklmnopqrstuvwxyz'; many(1000, function () { var n = 1 + R(25), s = R(2) ? '-' : '', p = R(n + 1); for (var i = 0; i < n; i++) s += (i === p ? '.' : '') + ds[R(10)]; if (R(2)) s += (R(2) ? 'e-' : 'e') + R(R(3) ? 30 : 320); return  parseFloat(s); });"),
];

#[test]
fn random_numbers_have_chromes_digits() {
    as_chrome("NUMBER_RANDOM", NUMBER_RANDOM.iter().map(|(seed, p)| format!("var seed = {seed};\n{VALUES}\n{p}")).collect());
}
