//! `BigInt`: its values, the operators, the global object and what other parts of the library do with one.
use super::*;

/// What the programs below print with. `B` shows a value with its type, `T` is a call's value or the kind of its error,
/// `E` prints the error with its message, `V` is an object that logs how it is converted.
const HELP: &str = r#"var log = [];
function B(v) { if (typeof v === 'bigint') return v + 'n'; if (typeof v === 'string') return "'" + v + "'"; if (v === 0 && 1 / v < 0) return '-0'; return typeof v === 'object' && v ? 'object' : String(v); }
function S() { var r = []; for (var i = 0; i < arguments.length; i++) r.push(B(arguments[i])); print(r.join(' ')); }
function T(f) { try { return B(f()); } catch (e) { return typeof e === 'object' && e ? e.name : 'threw ' + String(e); } }
function E(f) { try { print('no error', B(f())); } catch (e) { print(e.name + ': ' + e.message); } }
function V(n, v) { return {valueOf: function () { log.push(n + '.v'); return v; }, toString: function () { log.push(n + '.s'); return 's' + n; }}; }
"#;

/// Literals, `typeof`, truth, equality of one with another, and a value as text and as a key.
const BIGINT_VALUES: &[&str] = &[
    r#"S(0n, 1n, -1n, 9007199254740993n, 18446744073709551615n, 18446744073709551616n, 340282366920938463463374607431768211456n, 0xffn, 0XFFn, 0b101n, 0o17n, 1_000_000n, 0x0n, -0n, 0xdead_beef_dead_beef_dead_beefn);"#,
    r#"print(typeof 1n, typeof -1n, typeof Object(1n), typeof (1n + 1n)); print(1n, 0n, -5n, [1n, 2n], [[1n], -0n]);"#,
    r#"print(!0n, !1n, !!-1n, 0n ? 'y' : 'n', 1n ? 'y' : 'n', 0n || 'or', 1n && 'and', 0n ?? 'nullish', !Object(0n)); var n = 3n, r = []; while (n) { r.push(n); n--; } print(r.join()); do { n++; } while (!n); S(n); for (var i = 2n; i; i -= 1n) S(i); if (0n) print('no'); else print('yes');"#,
    // The same value made in another way is equal, whatever its length.
    r#"var a = 123456789012345678901234567890n, b = 123456789012345678901234567889n + 1n; print(a === b, a == b, a !== b, a != b, Object.is(a, b), Object.is(0n, -0n), Object.is(1n, 1), 1n === 1, 1n === 1n, 5n - 5n === 0n, -0n === 0n, 1n === -1n, 1n << 64n === 18446744073709551616n, a === -a);"#,
    r#"print(`${1n} ${-20n}`, 'a' + 1n, 1n + 'a', '' + 0n, 1n + '', [] + 1n, 1n + [2], String(-7n), String(Object(8n)), [1n, null, 2n].join('-'), 'x'.concat(1n, 2n), 1n + {});"#,
    // A key: the same property as its text, so an index when that is one.
    r#"var o = {1n: 'a', 0x10n: 'b', [2n]: 'c', [-1n]: 'd', 4294967295n: 'e', 18446744073709551616n: 'f'}; print(o[1], o['16'], o[2n], o['-1'], o[4294967295], o['18446744073709551616'], Object.keys(o).join()); var a = ['x', 'y']; print(a[1n], a[0n], a[2n], 1n in a, 2n in a, -1n in a); a[3n] = 'z'; print(a.length, delete a[3n], a.length, 3 in a); 'abc'[1n] === 'b' && print('string index');"#,
    r#"class A { 5n() { return 'five'; } static 6n = 'six'; get 7n() { return 'seven'; } [8n] = 'eight'; } var a = new A(); print(a[5](), A[6], a['7'], a[8], a[5].name, Object.keys(a).join()); var o = {1n() {}, 2n: function () {}, get 3n() { return 1; }}; print(o[1].name, o[2].name, Object.getOwnPropertyDescriptor(o, 3).get.name);"#,
    r#"var o = {}; Object.defineProperty(o, 1n, {value: 'v', enumerable: true}); print(o[1], o.hasOwnProperty(1n), Object.getOwnPropertyNames(o).join(), Object.getOwnPropertyDescriptor(o, 1n).value, o.propertyIsEnumerable(1n)); for (var k in o) print(typeof k, k);"#,
    r#"switch (2n) { case 2: print('number'); break; case '2': print('string'); break; case 4n - 2n: print('bigint'); break; default: print('none'); } switch (2) { case 2n: print('bigint'); break; default: print('none'); }"#,
    // A constant is made once; what is done with it does not change it.
    r#"function f() { var x = 7n; x++; return x; } print(f(), f(), f()); function g() { return 99999999999999999999999999n; } print(g() === g(), g() + 1n, g()); var r = []; for (var i = 0; i < 5; i++) r.push(10n * BigInt(i)); print(r.join());"#,
    r#"var big = 1n; for (var i = 1n; i <= 60n; i++) big *= i; print(big); print(big.toString(16)); for (i = 1n; i <= 60n; i++) big /= i; print(big); var a = 0n, b = 1n; for (i = 0; i < 300; i++) { var t = a + b; a = b; b = t; } print(a);"#,
    r#"print(typeof undefinedName, T(function () { return 1n(); }), T(function () { return new 1n(); }), T(function () { return 1n.x; }), T(function () { return 1n.x.y; }), T(function () { return 1n instanceof BigInt; }), T(function () { return 1 instanceof 1n; }), T(function () { return 'a' in 1n; }));"#,
];

/// The operators.
const BIGINT_OPERATORS: &[&str] = &[
    r#"var v = [0n, 1n, -1n, 2n, -2n, 7n, -7n, 63n, 64n, 18446744073709551615n, -18446744073709551616n, 123456789012345678901234567890n, -340282366920938463463374607431768211455n]; var f = [function (a, b) { return a + b; }, function (a, b) { return a - b; }, function (a, b) { return a * b; }, function (a, b) { return a / b; }, function (a, b) { return a % b; }, function (a, b) { return a & b; }, function (a, b) { return a | b; }, function (a, b) { return a ^ b; }]; for (var k = 0; k < f.length; k++) for (var i = 0; i < v.length; i++) { var r = []; for (var j = 0; j < v.length; j++) r.push(T(function () { return f[k](v[i], v[j]); })); print(k, i, r.join(' ')); }"#,
    r#"var v = [0n, 1n, -1n, 5n, -5n, 18446744073709551615n, -18446744073709551616n, 123456789012345678901234567890n], s = [0n, 1n, 2n, 63n, 64n, 65n, 200n, -1n, -64n, -200n]; for (var i = 0; i < v.length; i++) { var l = [], r = []; for (var j = 0; j < s.length; j++) { l.push(v[i] << s[j]); r.push(v[i] >> s[j]); } print(l.join(' ')); print(r.join(' ')); }"#,
    r#"var b = [0n, 1n, -1n, 2n, -2n, 10n, -3n], e = [0n, 1n, 2n, 3n, 64n, 65n]; for (var i = 0; i < b.length; i++) { var r = []; for (var j = 0; j < e.length; j++) r.push(b[i] ** e[j]); print(r.join(' ')); } E(function () { return 2n ** -1n; }); E(function () { return 0n ** -1n; }); E(function () { return 1n ** -1n; }); S(1n ** 100000000000000000000000n, 0n ** 100000000000000000000000n, (-1n) ** 100000000000000000000001n);"#,
    r#"var v = [0n, 1n, -1n, 5n, 18446744073709551615n, -18446744073709551616n, 340282366920938463463374607431768211455n]; for (var i = 0; i < v.length; i++) { var x = v[i], a = x, b = x, c = x, d = x; S(-x, ~x, ++a, --b, c++, c, d--, d); }"#,
    // A compound assignment, on a name, a property and an element.
    r#"var x = 5n, o = {p: 7n}, a = [9n]; x += 2n; o.p *= 3n; a[0] -= 10n; S(x, o.p, a[0]); x <<= 3n; o.p >>= 1n; a[0] **= 3n; S(x, o.p, a[0]); x &= 40n; o.p |= 5n; a[0] ^= 3n; S(x, o.p, a[0]); x /= 3n; o.p %= 4n; S(x, o.p, o.p++, ++o.p, o.p--, a[0]--, a[0]); x &&= 0n; x ||= 4n; x ??= 5n; S(x); x += 'a'; S(x);"#,
    // The two kinds of number do not mix, whichever side is which.
    r#"var f = [function (a, b) { return a + b; }, function (a, b) { return a - b; }, function (a, b) { return a * b; }, function (a, b) { return a / b; }, function (a, b) { return a % b; }, function (a, b) { return a ** b; }, function (a, b) { return a & b; }, function (a, b) { return a | b; }, function (a, b) { return a ^ b; }, function (a, b) { return a << b; }, function (a, b) { return a >> b; }, function (a, b) { return a >>> b; }]; for (var i = 0; i < f.length; i++) { var g = f[i]; E(function () { return g(1n, 1); }); E(function () { return g(1, 1n); }); print(T(function () { return g(1n, 1.5); }), T(function () { return g(1n, undefined); }), T(function () { return g(null, 1n); }), T(function () { return g(1n, true); }), T(function () { return g(NaN, 1n); }), T(function () { return g(1n, {}); }), T(function () { return g([], 1n); }), T(function () { return g(1n, '1'); }), T(function () { return g(1n, Symbol()); })); }"#,
    r#"E(function () { return 1n >>> 0n; }); E(function () { return 1n >>> 0; }); E(function () { return 0 >>> 1n; }); var x = 1n; E(function () { return x >>>= 1n; }); E(function () { return x + 1; }); E(function () { return x - 1; }); E(function () { return x += 1; }); E(function () { return 1 + x; }); S(x, x++, ++x);"#,
    r#"E(function () { return +1n; }); E(function () { return +Object(1n); }); E(function () { return 1n / 0n; }); E(function () { return 1n % 0n; }); E(function () { return 0n / 0n; }); E(function () { return 100000000000000000000000n % 0n; });"#,
    // Each side is converted once, the left one first, and only then do the kinds matter.
    r#"var f = ['+', '-', '*', '/', '%', '**', '&', '|', '^', '<<', '>>', '>>>', '<', '<=', '>', '>=', '=='], h = [function (a, b) { return a + b; }, function (a, b) { return a - b; }, function (a, b) { return a * b; }, function (a, b) { return a / b; }, function (a, b) { return a % b; }, function (a, b) { return a ** b; }, function (a, b) { return a & b; }, function (a, b) { return a | b; }, function (a, b) { return a ^ b; }, function (a, b) { return a << b; }, function (a, b) { return a >> b; }, function (a, b) { return a >>> b; }, function (a, b) { return a < b; }, function (a, b) { return a <= b; }, function (a, b) { return a > b; }, function (a, b) { return a >= b; }, function (a, b) { return a == b; }]; for (var i = 0; i < f.length; i++) { var g = h[i]; log = []; print(f[i], T(function () { return g(V('a', 6n), V('b', 2n)); }), log.join(' ')); log = []; print(f[i], T(function () { return g(V('a', 6n), V('b', 2)); }), log.join(' ')); log = []; print(f[i], T(function () { return g(V('a', 6), {valueOf: function () { log.push('stop'); throw new RangeError(); }}); }), log.join(' ')); log = []; print(f[i], T(function () { return g(Symbol(), V('b', 2n)); }), log.join(' ')); }"#,
    r#"var u = [['-', function (a) { return -a; }], ['~', function (a) { return ~a; }], ['+', function (a) { return +a; }], ['!', function (a) { return !a; }], ['typeof ', function (a) { return typeof a; }]]; for (var i = 0; i < u.length; i++) { var g = u[i][1]; log = []; print(u[i][0], T(function () { return g(V('a', 6n)); }), log.join(' ')); log = []; print(u[i][0], T(function () { return g(V('a', 6)); }), log.join(' ')); } var x = V('x', 6n); log = []; S(x++, x, log.join(' ')); x = V('x', 6n); log = []; S(--x, x, log.join(' ')); x = V('x', 6); log = []; S(x--, x, log.join(' '));"#,
    // One operand is converted once, and what that first call gave is what counts.
    r#"var n = 0; var r = ~{valueOf: function () { n++; return 1; }}; print(r, n);"#,
    r#"var n = 0, o = {valueOf: function () { return ++n; }}; S(~o, n); S(~o, n); S(-o, n); S(+o, n); S(~~o, n); var b = 0n, p = {valueOf: function () { return ++b; }}; S(~p, b); S(~p, b); S(-p, b); S(~~p, b); var k = 0, q = {valueOf: function () { return k++ ? 5n : 5; }}; S(~q, k); S(~q, k); var c = 0, s = {valueOf: function () { c++; return {}; }, toString: function () { c++; return '6'; }}; S(~s, c); print(T(function () { return ~{valueOf: function () { c++; throw new RangeError(); }}; }), c);"#,
    r#"S(Object(1n) + 1n, Object(6n) * Object(7n), Object(1n) + 'x', -Object(3n), ~Object(3n), Object(2n) ** 3n); var o = {}; o[Symbol.toPrimitive] = function (h) { log.push(h); return 5n; }; S(o + 1n, o * 2n, -o, o < 6n, o == 5n, `${o}`, log.join()); E(function () { return o + 1; });"#,
    // The same operator with one kind and then the other.
    r#"function add(a, b) { return a + b; } function lt(a, b) { return a < b; } function inc(a) { return ++a; } var v = [[1, 2], [1n, 2n], [1.5, 2], ['a', 2n], [3n, 4n], [2147483647, 1]]; for (var i = 0; i < 12; i++) { var p = v[i % 6]; S(add(p[0], p[1]), lt(p[0], p[1]), inc(p[0])); }"#,
];

/// How large one can get. A program here holds several values of 128 MiB.
const BIGINT_LIMIT: &[&str] = &[
    r#"var most = 1n << 1073741759n; S(most >> 1073741750n); E(function () { return 1n << 1073741760n; }); E(function () { return most * 2n; }); E(function () { return most + 1n; }); E(function () { return 2n ** 1073741824n; }); E(function () { return 1n << 100000000000000000000n; }); S(1n >> 100000000000000000000n, -1n >> 100000000000000000000n, 0n << 100000000000000000000n); E(function () { return 1n >> -100000000000000000000n; }); E(function () { return BigInt.asUintN(1073741824, -1n); }); var t = most; t++; print(t > most, most - 1n < most);"#,
];

/// Equality and order between a BigInt and everything else.
const BIGINT_COMPARE: &[&str] = &[
    r#"var v = [0n, 1n, -1n, 9007199254740993n, 18446744073709551616n, -18446744073709551617n], w = [0, -0, 1, -1, 0.5, 1.5, NaN, Infinity, -Infinity, 9007199254740992, 9007199254740994, 18446744073709552000, -18446744073709552000, 5e-324, 1.7976931348623157e308]; for (var i = 0; i < v.length; i++) { var r = []; for (var j = 0; j < w.length; j++) { var a = v[i], b = w[j]; r.push('' + +(a == b) + +(b == a) + +(a != b) + +(a === b) + +(a < b) + +(a <= b) + +(a > b) + +(a >= b) + +(b < a) + +(b <= a) + +(b > a) + +(b >= a)); } print(r.join(' ')); }"#,
    r#"var v = [0n, 1n, -1n, 255n, 18446744073709551616n], w = ['', ' ', '0', '-0', '1', '-1', '+1', ' 1 ', '1n', '1.0', '1e0', '0xff', '-0xff', '0b1', '0o377', 'abc', 'Infinity', 'NaN', '18446744073709551616', '1_0', '\n1\t', '0x', '--1', '\u00a01']; for (var i = 0; i < v.length; i++) { var r = []; for (var j = 0; j < w.length; j++) { var a = v[i], b = w[j]; r.push('' + +(a == b) + +(b == a) + +(a != b) + +(a < b) + +(a <= b) + +(a > b) + +(a >= b) + +(b < a) + +(b <= a) + +(b > a) + +(b >= a)); } print(r.join(' ')); }"#,
    r#"var v = [0n, 1n, 2n], w = [true, false, null, undefined, [], [1], ['1'], [1n], {}, Object(1n), Object(1), new Boolean(true), new String('1')]; for (var i = 0; i < v.length; i++) { var r = []; for (var j = 0; j < w.length; j++) { var a = v[i], b = w[j]; r.push('' + +(a == b) + +(b == a) + +(a === b) + +(a < b) + +(a <= b) + +(a > b) + +(a >= b)); } print(r.join(' ')); }"#,
    r#"print(1n == Symbol(), Symbol() == 1n, 1n != Symbol()); E(function () { return 1n < Symbol(); }); E(function () { return Symbol() < 1n; }); print(Object(1n) == Object(1n), Object(1n) == 1n, 1n == Object(1n), Object(1n) === 1n, 1n < Object(2n), Object(2n) <= '2', V('a', 1n) == 1, 1 == V('a', 1n), V('a', 1) == 1n, V('a', '1') == 1n);"#,
    r#"var v = [0n, 1n, -1n, 2n, 4294967296n, 18446744073709551615n, 18446744073709551616n, 18446744073709551617n, -18446744073709551616n, -18446744073709551617n]; for (var i = 0; i < v.length; i++) { var r = []; for (var j = 0; j < v.length; j++) r.push('' + +(v[i] < v[j]) + +(v[i] <= v[j]) + +(v[i] > v[j]) + +(v[i] >= v[j]) + +(v[i] == v[j]) + +(v[i] === v[j])); print(r.join(' ')); }"#,
    r#"var a = [3n, 1, 2n, '10', 0n, 5, -1n, 2.5]; print(a.slice().sort().join(), a.slice().sort(function (x, y) { return x < y ? -1 : x > y ? 1 : 0; }).join()); E(function () { return [2n, 1n].sort(function (x, y) { return x - y; }).join(); }); print([1n, 2n, 3n].indexOf(2n), [1n, 2n, 3n].indexOf(2), [1n, 2n].includes(2n), [1n, 2n].includes(2), [1n, 2n, 1n].lastIndexOf(1n), [18446744073709551616n].includes(1n << 64n));"#,
    r#"var v = [0n, 1n, 2n, -1n, 9007199254740992n, 9007199254740993n, 18446744073709551616n], w = [[1.5], ['1.5'], ['-0.5'], [' 1 '], ['1n'], ['0xff'], ['1e0'], ['9007199254740993'], ['18446744073709551617'], ['Infinity'], ['x'], [], Object('1.5'), Object('2'), {toString: function () { return '1.5'; }}, {valueOf: function () { return '9007199254740993'; }}]; for (var i = 0; i < v.length; i++) { var r = [], q = []; for (var j = 0; j < w.length; j++) { var a = v[i], b = w[j], o = Object(a); r.push('' + +(a < b) + +(a <= b) + +(a > b) + +(a >= b) + +(o < b) + +(o >= b)); q.push('' + +(b < a) + +(b <= a) + +(b > a) + +(b >= a) + +(b < o) + +(b >= o) + +(a == b)); } print(r.join(' ')); print(q.join(' ')); }"#,
    r#"print(V('a', 1n) < V('b', '1.5'), V('c', '1.5') > V('d', 1n), V('e', 1n) < '1.5', 1n < V('f', '1.5'), V('g', 2n) > V('h', 1n), V('i', '2') > V('j', '10'), log.join()); log = []; E(function () { return 1n < V('a', Symbol()); }); E(function () { return V('b', Symbol()) < V('c', 1n); }); E(function () { return V('d', 1n) >= V('e', Symbol()); }); E(function () { return 1n < {valueOf: function () { throw new RangeError('mine'); }}; }); E(function () { return 1n < {valueOf: function () { return {}; }, toString: function () { return {}; }}; }); var h = {}; h[Symbol.toPrimitive] = function (x) { log.push(x); return '1.5'; }; print(1n < h, h > 1n, 1n == h, log.join());"#,
];

/// `BigInt` itself, its two functions, its prototype and the wrapper objects.
const BIGINT_OBJECT: &[&str] = &[
    r#"print(typeof BigInt, BigInt.name, BigInt.length, Object.getPrototypeOf(BigInt) === Function.prototype, Object.getOwnPropertyNames(BigInt).join(' '), Object.getOwnPropertyNames(BigInt.prototype).join(' '), Object.getOwnPropertySymbols(BigInt.prototype).length, BigInt.prototype[Symbol.toStringTag], Object.prototype.toString.call(1n), Object.prototype.toString.call(Object(1n)), Object.prototype.toString.call(BigInt.prototype), Object.getPrototypeOf(BigInt.prototype) === Object.prototype, typeof BigInt.prototype); var d = Object.getOwnPropertyDescriptor(BigInt.prototype, Symbol.toStringTag); print(d.writable, d.enumerable, d.configurable); d = Object.getOwnPropertyDescriptor(BigInt, 'prototype'); print(d.writable, d.enumerable, d.configurable); d = Object.getOwnPropertyDescriptor(globalThis, 'BigInt'); print(d.writable, d.enumerable, d.configurable);"#,
    r#"var fs = [[BigInt, 'asIntN'], [BigInt, 'asUintN'], [BigInt.prototype, 'toString'], [BigInt.prototype, 'valueOf'], [BigInt.prototype, 'constructor']]; for (var i = 0; i < fs.length; i++) { var d = Object.getOwnPropertyDescriptor(fs[i][0], fs[i][1]); print(fs[i][1], d.value.name, d.value.length, d.writable, d.enumerable, d.configurable, 'prototype' in d.value, T(function () { return new d.value(1n); })); }"#,
    r#"S(BigInt(1), BigInt(-0), BigInt(9007199254740991), BigInt(1e21), BigInt(-1e21), BigInt(1.7976931348623157e308), BigInt(true), BigInt(false), BigInt(5n), BigInt(''), BigInt(' 12 '), BigInt('-12'), BigInt('+12'), BigInt('0xff'), BigInt('0B11'), BigInt('0o17'), BigInt([]), BigInt([7]), BigInt(['0x7']), BigInt(Object(3n)), BigInt(new Number(4)), BigInt(new String('5')), BigInt('00012'), BigInt('\u00a0\n12\ufeff'));"#,
    r#"var bad = [1.5, NaN, Infinity, -Infinity, 0.1, 5e-324, undefined, null, 'abc', '1n', '1.0', '1e3', '-0xff', '+0x1', '0x', '1_000', '- 1', '1 2', 'Infinity', {}, [1, 2], [undefined], function () {}, -1.5, 1e-7, 'a long text that is no number at all, and then some more of it, so that it would have to be cut']; for (var i = 0; i < bad.length; i++) if (typeof bad[i] !== 'function') E(function () { return BigInt(bad[i]); }); E(function () { return BigInt(); }); E(function () { return BigInt(Symbol('s')); }); E(function () { return new BigInt(1); }); E(function () { return new BigInt(); });"#,
    r#"S(BigInt(V('a', 7)), BigInt(V('b', '8')), log.join()); var o = {}; o[Symbol.toPrimitive] = function (h) { return h === 'number' ? 42 : 'no'; }; S(BigInt(o)); E(function () { return BigInt({valueOf: function () { throw new RangeError('mine'); }}); }); E(function () { return BigInt({valueOf: function () { return {}; }, toString: function () { return {}; }}); }); class A extends BigInt {} E(function () { return new A(1); }); S(BigInt.call({}, 1), BigInt.apply(null, ['2']), [1, 2].map(BigInt).length);"#,
    r#"var bits = [0, 1, 2, 7, 8, 63, 64, 65, 128, 200], v = [0n, 1n, -1n, 127n, 128n, 255n, -128n, -129n, 9223372036854775807n, 9223372036854775808n, 18446744073709551615n, 18446744073709551616n, -18446744073709551617n, 123456789012345678901234567890123456789012n]; for (var i = 0; i < bits.length; i++) { var a = [], b = []; for (var j = 0; j < v.length; j++) { a.push(BigInt.asIntN(bits[i], v[j])); b.push(BigInt.asUintN(bits[i], v[j])); } print(a.join(' ')); print(b.join(' ')); }"#,
    r#"S(BigInt.asIntN(3, '25'), BigInt.asUintN('3', 25n), BigInt.asIntN(2.9, 7n), BigInt.asUintN(undefined, 1n), BigInt.asUintN(null, 1n), BigInt.asIntN(8, true), BigInt.asUintN(8, [300n]), BigInt.asIntN(9007199254740991, -5n), BigInt.asUintN(9007199254740991, 5n), BigInt.asIntN(-0.5, 1n)); E(function () { return BigInt.asIntN(-1, 1n); }); E(function () { return BigInt.asUintN(9007199254740992, 1n); }); E(function () { return BigInt.asUintN(Infinity, 1n); }); E(function () { return BigInt.asIntN(8, 1); }); E(function () { return BigInt.asUintN(8, 1.5); }); E(function () { return BigInt.asIntN(8); }); E(function () { return BigInt.asIntN(); }); E(function () { return BigInt.asIntN(8, null); }); E(function () { return BigInt.asIntN(8, 'x'); }); E(function () { return BigInt.asIntN(8, Symbol()); }); E(function () { return BigInt.asIntN(1n, 1n); }); E(function () { return BigInt.asUintN(9007199254740991, -1n); }); print(T(function () { return BigInt.asIntN(V('b', 8), V('x', 300n)); }), T(function () { return BigInt.asIntN(V('b', -1), V('y', 300n)); }), log.join());"#,
    r#"var v = [0n, 1n, -1n, 255n, -256n, 18446744073709551616n, -123456789012345678901234567890n]; for (var i = 0; i < v.length; i++) print(v[i].toString(), v[i].toString(2), v[i].toString(3), v[i].toString(8), v[i].toString(16), v[i].toString(36), v[i].toString(undefined), v[i].toString('7'), v[i].toString(10.9)); var bad = [1, 37, 0, -2, NaN, null, Infinity, 'a', 4294967298]; for (i = 0; i < bad.length; i++) E(function () { return 5n.toString(bad[i]); }); E(function () { return 5n.toString(Symbol()); }); E(function () { return 5n.toString(16n); });"#,
    r#"var p = BigInt.prototype, bad = [1, '1', true, null, undefined, {}, [1n], Symbol('s'), Object.create(p), Object.create(Object(1n)), p, new Number(1), function () {}]; for (var i = 0; i < bad.length; i++) { E(function () { return p.toString.call(bad[i], 99); }); E(function () { return p.valueOf.call(bad[i]); }); } S(p.toString.call(3n), p.toString.call(Object(3n), 2), p.valueOf.call(Object(3n)));"#,
    r#"var o = Object(5n); print(typeof o, o instanceof BigInt, o.constructor === BigInt, Object.getPrototypeOf(o) === BigInt.prototype, Object.keys(o).length, Object.getOwnPropertyNames(o).length, o == 5n, o === 5n, o + 1n, o.valueOf() === 5n, o.toString(2), `${o}`, Object(o) === o); o.x = 1; print(o.x, Object.isExtensible(o)); o.valueOf = function () { return 9n; }; print(o + 1n, o == 9n, String(o)); o.toString = function () { return 'mine'; }; print(String(o), BigInt.prototype.toString.call(o));"#,
    r#"BigInt.prototype.half = function () { return typeof this + (this / 2n); }; BigInt.prototype.strict = function () { 'use strict'; return typeof this; }; Object.defineProperty(BigInt.prototype, 'me', {get: function () { 'use strict'; return this; }}); print(8n.half(), 8n.strict(), 8n.me === 8n, 8n['half']()); var x = 1n; x.y = 2; print(x.y, x.constructor === BigInt, x.hasOwnProperty('y')); (function () { 'use strict'; print(T(function () { x.y = 1; }), T(function () { x[0] = 1; }), T(function () { delete x.y; return 'fine'; })); })(); print(T(function () { 'use strict'; x.y = 1; }));"#,
    r#"BigInt.prototype.toString = function () { return 'changed'; }; print(`${1n}`, 1n + '', String(1n), [1n].join(), 1n.toString(), {[1n]: 'k'}[1], Object(1n) + ''); BigInt.prototype.valueOf = function () { return 'v'; }; print(1n + 'a', Object(1n) + 'a', 1n + 1n);"#,
];

/// What the rest of the library does with one.
const BIGINT_ELSEWHERE: &[&str] = &[
    r#"S(Number(5n), Number(-5n), Number(0n), Number(9007199254740993n), Number(9007199254740995n), Number(1n << 1023n), Number(1n << 1024n), Number(-(1n << 1024n)), Number(Object(5n)), Number(V('a', 6n)), Number((1n << 1024n) - (1n << 970n)), Number((1n << 1024n) - (1n << 970n) - 1n)); var w = new Number(7n); print(typeof w, w + 1, w.toFixed(1)); class N extends Number {} print(new N(8n) + 1); E(function () { return Number.prototype.toString.call(1n); });"#,
    r#"var fs = ['abs', 'floor', 'max', 'pow', 'sqrt', 'round', 'sign', 'imul', 'clz32', 'fround', 'hypot', 'min', 'atan2']; for (var i = 0; i < fs.length; i++) print(fs[i], T(function () { return Math[fs[i]](1n); }), T(function () { return Math[fs[i]](1, 2n); })); E(function () { return Math.max(1n); }); E(function () { return isNaN(1n); }); E(function () { return isFinite(1n); }); S(Number.isInteger(1n), Number.isSafeInteger(1n), Number.isNaN(1n), Number.isFinite(1n), parseInt(12n), parseFloat(12n), parseInt('12n'), parseInt(99999999999999999999n));"#,
    r#"E(function () { return (1).toFixed(1n); }); E(function () { return (1).toString(2n); }); E(function () { return 'abc'.charAt(1n); }); E(function () { return 'abc'.slice(1n); }); E(function () { return 'a'.repeat(2n); }); E(function () { return [1, 2].slice(1n); }); E(function () { return [1, 2].at(1n); }); E(function () { return String.fromCharCode(65n); }); E(function () { return [1, 2].fill(0, 1n); }); E(function () { return 'ab'.at(0n); }); print('a1b'.indexOf(1n), 'a1b'.split(1n).join('|'), 'a1b1'.replace(1n, 2n), 'a1b1'.replaceAll(1n, 2n), '1'.padStart(3, 0n), '12'.startsWith(1n), '12'.includes(2n), '1'.localeCompare(1n), String.raw({raw: [1n, 2n]}, 3n));"#,
    r#"var a = new Array(3n); print(a.length, a[0] === 3n); E(function () { [].length = 1n; }); E(function () { var x = []; x.length = V('l', 2n); }); print([1n, [2n, [3n]]].flat(Infinity).join(), [1n, 2n, 3n].reduce(function (x, y) { return x + y; }), [3n, 4n].map(function (x) { return x * x; }).join(), Array.isArray(1n), Array.prototype.join.call(1n), Array.prototype.slice.call(1n).length, [1n, 2n].toString(), [1n].concat(2n).length, [0n, 1n].filter(Boolean).join(), [1n, 2n].reverse().join(), [1n, 2n].find(function (x) { return x > 1; }));"#,
    r#"print(Object.keys(1n).length, Object.getOwnPropertyNames(1n).length, Object.getPrototypeOf(1n) === BigInt.prototype, Object.isFrozen(1n), Object.freeze(1n), Object.isExtensible(1n), Object.assign({}, 1n, {a: 2n}).a, Object.entries({a: 1n}).join(), Object.is(NaN, 1n)); E(function () { return Object.create(1n); }); E(function () { return Object.defineProperty(1n, 'a', {}); }); E(function () { return Object.setPrototypeOf({}, 1n); }); print(Object.setPrototypeOf(1n, null), {...1n} instanceof Object, Object.keys({...{a: 1n}}).join(), Boolean(0n), Boolean(1n), new Boolean(0n).valueOf()); for (var k in 1n) print('no', k);"#,
    r#"print(T(function () { for (var x of 1n) print(x); }), T(function () { return [...1n]; }), T(function () { return 1n.nothing(); })); E(function () { throw 1n; }); try { throw 5n; } catch (e) { S(e); } print(new Error(1n).message, new Error('m', {cause: 2n}).cause, Symbol(3n).toString(), Symbol.for(4n).description); E(function () { return (function () {}).apply(null, 1n); }); E(function () { return Reflect.ownKeys(1n); }); print(T(function () { return null[1n]; }), T(function () { return undefined[1n] = 1; }));"#,
    r#"function sloppy() { return typeof this; } function strict() { 'use strict'; return typeof this; } print(sloppy.call(1n), strict.call(1n), sloppy.apply(1n), strict.bind(1n)()); var x = 1n, y = x; y += 1n; S(x, y); (function (a, b) { S(a, b, arguments.length); })(1n, 2n); (function (a = 3n) { S(a); })(); print(((...r) => r.join())(1n, 2n), void 1n, (1n, 2n));"#,
    r#"var v = [-1, 1.5, 4294967296, NaN, 'a', undefined, '-1', Infinity]; for (var i = 0; i < v.length; i++) E(function () { [].length = v[i]; }); E(function () { [1].length = Symbol(); }); var a = [1, 2, 3]; a.length = '2'; print(a.join()); a.length = null; print(a.length); E(function () { a.length = {valueOf: function () { throw new RangeError('mine'); }}; });"#,
    r#"print([1n, 2n, 3n].values().map(function (x) { return x * 2n; }).toArray().join(), [1n, 2n].values().reduce(function (x, y) { return x + y; }), [0n, 1n].values().filter(Boolean).toArray().length, [1n, 2n].values().some(function (x) { return x > 1; }), Iterator.from([5n]).next().value, Iterator.concat([1n], [2n]).toArray().join()); E(function () { return [1].values().take(1n); }); E(function () { return [1].values().drop(1n); }); E(function () { return Iterator.from(1n); }); E(function () { return [1n].values().flatMap(function (x) { return x; }).next(); }); E(function () { return Math.sumPrecise([1n]); }); E(function () { return Math.sumPrecise(1n); }); E(function () { return Math.sumPrecise([1, 2n]); });"#,
];

/// As a key of a `Map` or a member of a `Set`: equal values are one key, and never the number's or the text's.
const BIGINT_AS_KEYS: &[&str] = &[
    r#"var m = new Map([[1n, 'big'], [1, 'one'], ['1', 'text']]); S(m.size, m.get(1n), m.get(BigInt('1')), m.get(1), m.get('1'), m.get(Object(1n)), m.has(2n - 1n), m.has(-1n)); m.set(2n ** 200n, 'huge'); m.set(0n, 'z'); S(m.get(2n ** 199n * 2n), m.get(-0n), m.get(0), m.has(-(2n ** 200n)), m.size); m.set(3n - 2n, 'again'); S(m.size, m.get(1n), m.delete(1n), m.delete(1n), m.has(1n), m.get(1), m.size); m.forEach(function (v, k) { S(k, v); });"#,
    r#"var s = new Set([1n, 1, 1n, 2n - 1n, '1', 18446744073709551616n, 1n << 64n, 0n, -0n, 0, -0]); S(s.size); s.forEach(function (v) { S(v); }); for (var i = 0; i < 300; i++) s.add(BigInt(i % 100) << 64n); S(s.size, s.has(99n << 64n), s.has(99n), s.has(100n << 64n));"#,
    r#"var a = new Set([1n, 1, 1n << 64n]), b = new Set([2n - 1n, '1', 18446744073709551616n]); S(a.union(b).size, a.intersection(b).size, a.difference(b).size, a.symmetricDifference(b).size, a.isSubsetOf(b), a.isDisjointFrom(b), new Set([1n]).isSubsetOf(a), new Set([1]).union(new Set([1n])).size); var g = Map.groupBy([1, 2, 3, 4, 5], function (x) { return BigInt(x % 2); }); S(g.size, g.get(1n).join(), g.get(0n).join(), g.get(1)); S(new Map().delete(1n), new Map([[1, 1]]).has(1n), Object.keys(Object.groupBy([1, 2], function (x) { return BigInt(x); })).join());"#,
];

/// `JSON` with one.
const BIGINT_JSON: &[&str] = &[
    r#"E(function () { return JSON.stringify(1n); }); E(function () { return JSON.stringify({a: [1n]}); }); E(function () { return JSON.stringify(Object(1n)); }); S(JSON.stringify({a: 1n}, function (k, v) { return typeof v === 'bigint' ? v + 'n' : v; }), JSON.stringify([1], function (k, v) { return k === '0' ? 'x' : v; }), JSON.stringify({1: 'a', 2: 'b'}, [1n, 2]), JSON.stringify([1], null, 2n), JSON.parse(5n)); BigInt.prototype.toJSON = function (k) { return typeof this + this + k; }; S(JSON.stringify(1n), JSON.stringify({a: 1n, b: Object(2n)}), JSON.stringify([3n])); BigInt.prototype.toJSON = function () { 'use strict'; return typeof this; }; S(JSON.stringify(1n));"#,
];

/// What needs a part that is not built: the locales' formats and the typed arrays.
const MUST_STOP: &[&str] = &[
    "print(typeof BigInt.prototype.toLocaleString);",
    "print((1234n).toLocaleString());",
    "print(typeof BigInt64Array);",
];

fn with_help(programs: &[&str]) -> Vec<String> {
    programs.iter().map(|p| format!("{HELP}{p}")).collect()
}

#[test]
fn values_answer_as_chrome_does() {
    as_chrome("BIGINT_VALUES", with_help(BIGINT_VALUES));
}

#[test]
fn operators_answer_as_chrome_does() {
    as_chrome("BIGINT_OPERATORS", with_help(BIGINT_OPERATORS));
}

#[test]
fn the_largest_value_is_chromes() {
    as_chrome_unmoved("BIGINT_LIMIT", with_help(BIGINT_LIMIT));
}

#[test]
fn comparisons_answer_as_chrome_does() {
    as_chrome("BIGINT_COMPARE", with_help(BIGINT_COMPARE));
}

#[test]
fn the_global_object_answers_as_chrome_does() {
    as_chrome("BIGINT_OBJECT", with_help(BIGINT_OBJECT));
}

#[test]
fn the_rest_of_the_library_answers_as_chrome_does() {
    as_chrome("BIGINT_ELSEWHERE", with_help(BIGINT_ELSEWHERE));
}

#[test]
fn keys_answer_as_chrome_does() {
    as_chrome("BIGINT_AS_KEYS", with_help(BIGINT_AS_KEYS));
}

#[test]
fn json_answers_as_chrome_does() {
    as_chrome("BIGINT_JSON", with_help(BIGINT_JSON));
}

#[test]
fn what_bigint_lacks_stops_the_program() {
    must_stop(MUST_STOP);
}

/// Work on a long BigInt is work, wherever it is done: in an operator, a comparison, a conversion or a table's key. That
/// a comparison was stopped is never an answer, in a row of elements the store lends either.
#[test]
fn one_operation_on_a_long_bigint_stops_at_the_interrupt_word() {
    use sg_vm::{model::Model, Halt, Vm};
    use std::sync::{atomic::AtomicU64, Arc};
    let cases = [
        ("typeof x; x ? 1 : 2; x == 1; x < 1.5; x === 1n", false),
        ("x + y", true),
        ("x * y", true),
        ("x / 3n", true),
        ("-x", true),
        ("~x", true),
        ("var z = x; z++", true),
        ("x == y", true),
        ("x === y", true),
        ("x < y", true),
        ("Object.is(x, y)", true),
        ("[x].includes(y)", true),
        ("[x].indexOf(y)", true),
        ("[1, 2n, x, 3].indexOf(y)", true),
        ("[x].lastIndexOf(y)", true),
        ("[1, 2n, 'x', , 3].indexOf(y)", false),
        ("Object.defineProperty(Object.freeze({x: x}), 'x', {value: y})", true),
        ("String(x)", true),
        ("BigInt.asIntN(90000000, x)", true),
        ("new Set([x])", true),
    ];
    for ((work, long), lends) in cases.iter().flat_map(|&case| [(case, false), (case, true)]) {
        let mut vm = Vm::new(Model::new(1 << 17, 0)).unwrap();
        vm.scope().store().lend_elements(lends);
        assert!(sg_builtins::install(&vm).is_ok());
        let load = |vm: &Vm<Model>, source: &str| vm.load(&sg_bytecode::compile(source, 1 << 20).expect("compiles")).expect("verifies");
        let make = load(&vm, "var x = 1n << 80000000n, y = 1n << 80000000n;");
        assert!(vm.run(make).is_ok(), "nothing interrupts this one");
        vm.set_interrupt(Arc::new(AtomicU64::new(7)), 7);
        let program = load(&vm, work);
        assert_eq!(matches!(vm.run(program), Err(Halt::Interrupted)), long, "{work}, lent: {lends}");
    }
}
