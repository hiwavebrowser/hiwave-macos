//! `String` and its prototype.
use super::*;
use sg_vm::{Host, Side, Zone};

/// What the programs below print with. `U` shows a value's code units, so that a lone half of a pair can be told from
/// what `print` makes of it; `S` prints values so; `T` is a call's value or the kind of its error; `E` prints the
/// error with its message; `L` is an object that logs how it is converted.
const HELP: &str = r#"var log = [];
function U(v) { if (Array.isArray(v)) { var l = []; for (var j = 0; j < v.length; j++) l.push(U(v[j])); return '[' + l.join(' ') + ']'; } if (typeof v !== 'string') return typeof v === 'object' && v ? 'object' : String(v); var r = "'", from = 0; for (var i = 0; i < v.length; i++) { var c = v.charCodeAt(i); if (c < 32 || c > 126) { r += v.slice(from, i) + '<' + c + '>'; from = i + 1; } } return r + v.slice(from) + "'"; }
function S() { var r = []; for (var i = 0; i < arguments.length; i++) r.push(U(arguments[i])); print(r.join(' ')); }
function T(f) { try { return U(f()); } catch (e) { return typeof e === 'object' && e ? e.name : 'threw ' + String(e); } }
function E(f) { try { print('no error', U(f())); } catch (e) { print(e.name + ': ' + e.message); } }
function L(n, v) { return {toString: function () { log.push(n + '.s'); return v; }, valueOf: function () { log.push(n + '.v'); return v; }}; }
"#;

/// `String` itself, its own functions, the wrapper objects and what a string has as properties.
const STRING_OBJECT: &[&str] = &[
    r#"S(String(), String(undefined), String(null), String(true), String(0), String(-0), String(1e21), String(0.1), String(NaN), String('a'), String([1, [2, 3]]), String({}), String(Symbol()), String(Symbol('')), String(Symbol('d')), String(Symbol.iterator), String(function () {}.name), String(new String('w')), String({toString: function () { return 5; }})); print(typeof String(5), typeof String(new String('w')));"#,
    r#"var w = new String('abc'); print(typeof w, w.length, w[0], w[2], w[3], w + '', w == 'abc', w === 'abc', w == new String('abc'), Object.prototype.toString.call(w), w instanceof String, Object.getPrototypeOf(w) === String.prototype, w.constructor === String, w.valueOf(), typeof w.valueOf(), w.toString()); print(new String().length, new String(undefined).length, new String(null).length, new String(12).length, new String([1, 2]).length); print(T(function () { return new String(Symbol('x')); }), T(function () { return new String(Object.create(null)); }));"#,
    r#"print(Object.getOwnPropertyNames(String).join(' ')); print(Object.getOwnPropertyNames(String.prototype).join(' ')); var s = Object.getOwnPropertySymbols(String.prototype); for (var i = 0; i < s.length; i++) print(String(s[i])); print(Object.getOwnPropertySymbols(String).length, Object.keys(String).length, Object.keys(String.prototype).length);"#,
    r#"var names = ['fromCharCode', 'fromCodePoint', 'raw']; for (var i = 0; i < 3; i++) { var d = Object.getOwnPropertyDescriptor(String, names[i]); print(names[i], d.value.length, d.value.name, d.writable, d.enumerable, d.configurable, 'prototype' in d.value, T(function () { return new d.value(1); })); } var p = ['length', 'name', 'prototype']; for (i = 0; i < 3; i++) { d = Object.getOwnPropertyDescriptor(String, p[i]); print(p[i], U(d.value), d.writable, d.enumerable, d.configurable); } d = Object.getOwnPropertyDescriptor(globalThis, 'String'); print(d.value === String, d.writable, d.enumerable, d.configurable, typeof String, Object.getPrototypeOf(String) === Function.prototype); d = Object.getOwnPropertyDescriptor(String.prototype, 'constructor'); print(d.value === String, d.writable, d.enumerable, d.configurable);"#,
    r#"var p = String.prototype; print(p.trimLeft === p.trimStart, p.trimRight === p.trimEnd, p.trimLeft.name, p.trimRight.name, p.toString === p.valueOf, T(function () { return new p.trim(); }), T(function () { return new p.toString(); }));"#,
    r#"var p = String.prototype; print(typeof p, p.length, p == '', Object.prototype.toString.call(p), Object.getPrototypeOf(p) === Object.prototype, U(p.valueOf()), U(p.trim()), U(p.concat('x'))); var d = Object.getOwnPropertyDescriptor(p, 'length'); print(d.value, d.writable, d.enumerable, d.configurable); p.length = 5; print(p.length, delete p.length); p.extra = 'e'; p[1] = 'one'; print('a'.extra, 'a'[0], 'a'[1], 'ab'[1], new String('a')[1], 'a'[2], Object.getOwnPropertyNames(p)[0], delete p[1], 'a'[1]);"#,
    // A wrapper's own properties: its characters, other indices, `length`, then the names as they came.
    r#"var w = new String('ab'); w.z = 1; w[5] = 'five'; w[3] = 'three'; w.a = 2; w['01'] = 3; w[4294967295] = 4; w[-1] = 5; print(Object.getOwnPropertyNames(w).join(' ')); print(Object.keys(w).join(' ')); var r = []; for (var k in w) r.push(k); print(r.join(' ')); print(Object.values(w).join(' ')); print(Object.entries(w).join(' ')); print(w.length, w[5], w[2]); w[2] = 'two'; print(w[2], w.length, Object.getOwnPropertyNames(w).join(' '));"#,
    r#"var w = new String('ab'); function show(k) { var d = Object.getOwnPropertyDescriptor(w, k); print(k, d ? U(d.value) + ' ' + d.writable + ' ' + d.enumerable + ' ' + d.configurable : d); } show(0); show('1'); show(2); show('length'); show(-0); show('00'); show(-1); show('1.0'); show(1.5); var d = Object.getOwnPropertyDescriptor('xyz', 1); print(d.value, d.writable, d.enumerable, d.configurable, Object.getOwnPropertyNames('xyz').join(' '), Object.keys('xyz').join(' '), Object.getOwnPropertyNames('').join(' '));"#,
    r#"var w = new String('ab'); w[0] = 'X'; w.length = 9; print(w[0], w.length, delete w[0], delete w.length, delete w[2], delete w.nothing); (function () { 'use strict'; print(T(function () { w[0] = 'X'; }), T(function () { w[0] = 'a'; }), T(function () { w.length = 2; }), T(function () { delete w[1]; }), T(function () { delete w.length; }), T(function () { w[2] = 'c'; return w[2]; }), T(function () { return delete w[2]; }), w[2]); })();"#,
    r#"(function () { 'use strict'; print(T(function () { 'ab'[0] = 'X'; }), T(function () { 'ab'[5] = 'X'; }), T(function () { 'ab'.length = 1; }), T(function () { 'ab'.x = 1; }), T(function () { delete 'ab'[0]; }), T(function () { delete 'ab'.length; }), T(function () { return delete 'ab'[7]; })); })(); var s = 'ab'; s[0] = 'X'; s.length = 0; s.y = 1; print(s, s.length, s.y, delete s[0], delete s[9]);"#,
    // Defining an index or `length` is refused unless it changes nothing.
    r#"function D(k, d) { var w = new String('ab'); return T(function () { Object.defineProperty(w, k, d); return U(w[k]) + Object.getOwnPropertyNames(w).join(); }); } print(D(0, {value: 'a'}), D(0, {value: 'b'}), D(0, {}), D(0, {writable: false}), D(0, {writable: true}), D(0, {enumerable: true}), D(0, {enumerable: false}), D(0, {configurable: false}), D(0, {configurable: true}), D(0, {value: 'a', writable: false, enumerable: true, configurable: false}), D(0, {get: function () { return 'a'; }}), D(0, {set: undefined})); print(D('length', {value: 2}), D('length', {value: 3}), D('length', {writable: true}), D('length', {writable: false}), D('length', {enumerable: false}), D('length', {enumerable: true}), D('length', {configurable: true}), D('length', {get: undefined})); print(D(2, {value: 'c'}), D(2, {get: function () { return 'g'; }}), D(2, {value: 'c', enumerable: true, writable: true, configurable: true}), D('1', {value: 'x'}), D('01', {value: 'x'}), D(-1, {value: 'x'}));"#,
    r#"var w = new String('ab'); print(0 in w, 1 in w, 2 in w, '0' in w, '00' in w, -1 in w, 'length' in w, 'trim' in w, w.hasOwnProperty(1), w.hasOwnProperty(2), w.hasOwnProperty('length'), w.hasOwnProperty('trim'), 'ab'.hasOwnProperty(0), 'ab'.hasOwnProperty('length'), Object.hasOwn('ab', 1), Object.hasOwn('ab', 2), w.propertyIsEnumerable(0), w.propertyIsEnumerable('length'), 'ab'.propertyIsEnumerable(1), T(function () { return 0 in 'ab'; }));"#,
    r#"var w = new String('ab'); print(Object.isFrozen(w), Object.isSealed(w), Object.isExtensible(w)); Object.preventExtensions(w); print(Object.isFrozen(w), Object.isSealed(w), T(function () { 'use strict'; w.x = 1; }), T(function () { 'use strict'; w[2] = 1; })); var f = Object.freeze(new String('cd')); print(Object.isFrozen(f), f[0], Object.isFrozen(Object.freeze(new String(''))), Object.isFrozen('ab'), Object.isSealed('ab'), Object.isExtensible('ab'), Object.freeze('ab')); var g = new String('e'); g.x = 1; Object.seal(g); g.x = 2; print(g.x, delete g.x, Object.isSealed(g), Object.isFrozen(g));"#,
    r#"var o = Object.create(new String('abc')); print(o.length, o[1], 1 in o, o.hasOwnProperty(1), T(function () { return o.trim(); }), T(function () { return o.toString(); }), Object.prototype.toString.call(o)); o[1] = 'X'; o[7] = 'Y'; o.length = 4; print(o[1], o[7], o.length, Object.getOwnPropertyNames(o).join(' ')); print(T(function () { 'use strict'; o[1] = 'X'; }), T(function () { 'use strict'; o.length = 1; })); Object.defineProperty(o, 1, {value: 'own'}); print(o[1]); var r = []; for (var k in Object.create(new String('xy'))) r.push(k); print(r.join(' '));"#,
    r#"print('abc'[1], 'abc'['1'], 'abc'['01'], 'abc'[-1], 'abc'[1.5], 'abc'[3], 'abc'['length'], 'abc'[{toString: function () { return '2'; }}], 'abc'[NaN], 'abc'[null], 'abc'[4294967296], U('\ud83d\ude00'[0]), U('\ud83d\ude00'[1]), 'abc'.length, ''.length, ''[0]); var a = 'é日'; S(a[0], a[1], a.length);"#,
    // Conversions of a wrapper go through its `toString` and `valueOf`, whatever it holds.
    r#"var w = new String('abc'); w.toString = function () { return 'ts'; }; print(w + '', `${w}`, String(w), w == 'abc', w.length, w.trim(), String.prototype.toString.call(w)); w.valueOf = function () { return 'vo'; }; print(w + '', `${w}`, w == 'vo', w.concat('!')); w[Symbol.toPrimitive] = function (hint) { return hint; }; print(w + '', `${w}`, w.slice(0), T(function () { return +w; })); var x = new String('12'); print(+x, x * 2, x - 1, x + 1, x < '2', -x);"#,
    r#"var bad = [1, true, null, undefined, {}, [], ['a'], Symbol('s'), Object.create(String.prototype), function () {}, new Boolean(true)], r = []; for (var i = 0; i < bad.length; i++) r.push(T(function () { return String.prototype.toString.call(bad[i]); }), T(function () { return String.prototype.valueOf.call(bad[i]); })); print(r.join(' ')); S(String.prototype.toString.call('p'), String.prototype.valueOf.call(new String('w')), String.prototype.toString.call(String.prototype)); var w = new String('kept'); Object.setPrototypeOf(w, null); print(String.prototype.valueOf.call(w), w.length, w[0], T(function () { return w + ''; }), Object.prototype.toString.call(w)); w[Symbol.toStringTag] = 'Mine'; print(Object.prototype.toString.call(w));"#,
    // `new.target` gives the prototype, read after the argument is converted.
    r#"class M extends String { constructor(a, b) { super(a); this.b = b; } shout() { return this.trim() + '!'; } get size() { return this.length; } } var m = new M('sub', 2); print(m.shout(), m.size, m.b, m[1], m instanceof M, m instanceof String, Object.prototype.toString.call(m), typeof m.valueOf(), typeof m.concat('x'), m.slice(0, 2) instanceof M, Object.getOwnPropertyNames(m).join(' '), M.fromCharCode(65), Object.getPrototypeOf(M) === String, new M().length); class N extends String {} print(new N('x', 'y').length, new N(undefined).length, new N().length);"#,
    r#"function F() {} F.prototype = 5; class A extends String {} print(Object.getPrototypeOf(new A('a')) === A.prototype); var B = String.bind(null, 'bound'); print(B(), typeof B(), new B()[0], new B('z').length, Object.getPrototypeOf(new B()) === String.prototype, B.length, B.name); print(typeof String.call(new String('x'), 'y'), String.call({a: 1}, 5), String.apply(null, ['p', 'q']), T(function () { return String(Object.create(null)); }), T(function () { return String({toString: null, valueOf: function () { return 'vo'; }}); }), T(function () { return String({toString: function () { return {}; }, valueOf: function () { return {}; }}); }), T(function () { return String({toString: function () { return {}; }, valueOf: function () { return 7; }}); }), T(function () { return String({toString: function () { throw 'mine'; }}); }), T(function () { return String({toString: function () { return Symbol('q'); }}); }));"#,
    // A string is an array-like.
    r#"var a = Array.prototype; print(a.join.call('abc', '-'), a.slice.call('abc', 1).join('+'), a.map.call('abc', function (c, i) { return c + i; }).join(' '), a.indexOf.call('abc', 'c'), a.filter.call(new String('abc'), function (c) { return c !== 'b'; }).join(''), a.concat.call('ab', 'cd').length, typeof a.concat.call('ab', 'cd')[0], a.every.call('aaa', function (c) { return c === 'a'; }), a.includes.call('abc', 'b'), a.at.call('abc', -1), a.reduceRight.call('abc', function (x, y) { return x + y; })); print(T(function () { return a.push.call('abc', 'd'); }), T(function () { return a.push.call(new String('abc'), 'd'); }), T(function () { return a.reverse.call('ab'); }), T(function () { return a.reverse.call('a'); }), T(function () { return a.sort.call(new String('ba')); }), T(function () { return a.pop.call('abc'); }), T(function () { return a.shift.call('abc'); }), T(function () { return a.fill.call('abc', 'x'); }), T(function () { return a.pop.call(''); })); print(T(function () { return Math.max.apply(null, '1392'); }), Math.max.apply(null, new String('1392')), Object.assign({}, 'hi')[1], Object.assign({}, new String('hi'))[0], Object.keys(Object.assign({}, 'hi', null, 'ab', 'x')).join());"#,
    r#"S(String.fromCharCode(), String.fromCharCode(72, 105), String.fromCharCode(0), String.fromCharCode(65536 + 65), String.fromCharCode(-1), String.fromCharCode(-65471), String.fromCharCode(66.9), String.fromCharCode(-0.5), String.fromCharCode('67'), String.fromCharCode('0x44'), String.fromCharCode('x'), String.fromCharCode(null), String.fromCharCode(undefined), String.fromCharCode(NaN), String.fromCharCode(Infinity), String.fromCharCode(true), String.fromCharCode([69]), String.fromCharCode(4294967296 + 70), String.fromCharCode(9007199254740991), String.fromCharCode(1e21), String.fromCharCode(0xD83D, 0xDE00), String.fromCharCode(0xDE00), String.fromCharCode(255, 256), T(function () { return String.fromCharCode(Symbol()); }));"#,
    r#"String.fromCharCode(L('a', 65), L('b', '66'), 67, L('c', 68)); print(log.join(' ')); log = []; print(T(function () { return String.fromCharCode(L('a', 65), {valueOf: function () { throw 'stop'; }}, L('c', 68)); }), log.join(' ')); var many = []; for (var i = 0; i < 1000; i++) many.push(32 + i % 95); var s = String.fromCharCode.apply(null, many); print(s.length, s.slice(90, 110), s.charCodeAt(999)); many[999] = 0x4e00; s = String.fromCharCode.apply(5, many); print(s.length, s.charCodeAt(999), s.slice(90, 100)); many[0] = 0x100; s = String.fromCharCode.apply(5, many); print(s.length, s.charCodeAt(0), s.charCodeAt(1));"#,
    r#"S(String.fromCodePoint(), String.fromCodePoint(65, 0x1F600, 98), String.fromCodePoint(0), String.fromCodePoint(-0), String.fromCodePoint(0x10FFFF), String.fromCodePoint(0xFFFF), String.fromCodePoint(0x10000), String.fromCodePoint(0xD800), String.fromCodePoint(0xD83D, 0xDE00), String.fromCodePoint('67'), String.fromCodePoint('0x44'), String.fromCodePoint(''), String.fromCodePoint(null), String.fromCodePoint(false), String.fromCodePoint([69]), String.fromCodePoint(1e3)); var bad = [-1, 1.5, 0x110000, NaN, Infinity, -Infinity, undefined, 'x', {}, '-1', 1e300, 5e-324, Symbol()], r = []; for (var i = 0; i < bad.length; i++) r.push(T(function () { return String.fromCodePoint(bad[i]); })); print(r.join(' ')); print(T(function () { return String.fromCodePoint(L('a', 65), L('b', -1), L('c', 67)); }), log.join(' '));"#,
    r#"S(String.raw({raw: ['a', 'b', 'c']}, 1, 2, 3), String.raw({raw: ['a', 'b', 'c']}, 1), String.raw({raw: ['a', 'b', 'c']}), String.raw({raw: 'xyz'}, '-', '+'), String.raw({raw: []}, 1), String.raw({raw: ['only']}, 1), String.raw({raw: {}}), String.raw({raw: 5}), String.raw({raw: {length: 2, 0: 'p', 1: 'q'}}, 0), String.raw({raw: {length: 2}}, 0), String.raw({raw: {length: -1, 0: 'p'}}), String.raw({raw: {length: NaN, 0: 'p'}}), String.raw({raw: {length: '2.9', 0: 'p', 1: 'q', 2: 'r'}}, '|', '|'), String.raw({raw: ['\\n', '\n']}, undefined), String.raw({raw: ['a', 'b']}, null), String.raw({raw: [undefined, null]}, {}), String.raw({raw: ['\ud83d', '\ude00']}, '')); print(T(function () { return String.raw(); }), T(function () { return String.raw(null); }), T(function () { return String.raw({}); }), T(function () { return String.raw({raw: null}); }), T(function () { return String.raw('abc'); }), T(function () { return String.raw({raw: ['a', 'b']}, Symbol()); }), T(function () { return String.raw({raw: [Symbol()]}); }));"#,
    r#"var o = {get raw() { log.push('raw'); return {get length() { log.push('length'); return {valueOf: function () { log.push('length.v'); return 3; }}; }, get 0() { log.push('0'); return L('r0', 'a'); }, get 1() { log.push('1'); return L('r1', 'b'); }, get 2() { log.push('2'); return L('r2', 'c'); }}; }}; print(String.raw(o, L('s0', 1), L('s1', 2), L('s2', 3)), log.join(' ')); print(String.raw.call(null, {raw: ['x', 'y']}, 1), String.raw.length, String.raw.name);"#,
    r#"var s = 'abc'; print(typeof (function () { return this; }).call('p'), (function () { 'use strict'; return typeof this; }).call('p'), Object('p') instanceof String, Object('p') === Object('p'), 'p'.constructor === String, new Object('q').length, Object(s)[1]); String.prototype.self = function () { 'use strict'; return typeof this; }; Object.defineProperty(String.prototype, 'me', {get: function () { 'use strict'; return typeof this; }, configurable: true}); Object.defineProperty(String.prototype, 'sloppy', {get: function () { return typeof this; }, configurable: true}); print(s.self(), s.me, s.sloppy); String.prototype.trim = function () { return 'mine'; }; print(' a '.trim(), delete String.prototype.trim, typeof ' a '.trim);"#,
    r#"print('a' < 'b', 'a' < 'B', 'a' < 'ab', '' < 'a', 'ab' < 'a', '\ud83d\ude00' < '\uffff', 'é' > 'z', 'é' < '日', 'a' == new String('a'), 'a' === 'a', '10' < '9', '10' < 9, 'a' < 1, 'a' <= 'a', '\u0000' < '\u0001', 'ab' === 'a' + 'b', 'é' === '\u00e9', 'e\u0301' === '\u00e9'); print('5' * '2', '5' + 2, 5 + '2', '5' - 2, +'', +' 12 ', +'1x', +'0x1F', +'1e3', 'a' && 'b', '' || 'c', !'', !'a', typeof ('a' + null), 'a' + undefined + null + true + 1.5);"#,
    // These stopped until `String` was built.
    r#"print(typeof 'abc'.split);"#,
    r#"print('abc'.constructor === Object);"#,
    r#"print('' + Object('s'));"#,
    r#"(function () { 'use strict'; try { 'str'.trim = 1; print('assigned'); } catch (e) { print('threw'); } })();"#,
    r#"var s = 'str'; s.trim = 1; print('kept going');"#,
    r#"var skip = {length: 1, constructor: 1}, names = Object.getOwnPropertyNames(String.prototype), r = []; for (var i = 0; i < names.length; i++) { var n = names[i]; if (skip[n] === 1) continue; var d = Object.getOwnPropertyDescriptor(String.prototype, n), f = d.value; r.push(n + ':' + f.length + (f.name === n ? '' : '=' + f.name) + (d.writable ? 'w' : '') + (d.enumerable ? 'e' : '') + (d.configurable ? 'c' : '') + ('prototype' in f ? 'P' : '') + (Object.getPrototypeOf(f) === Function.prototype ? '' : '?') + Object.getOwnPropertyNames(f).join('+')); } print(r.join(' '));"#,
    r#"print('abc'.toUpperCase());"#,
    r#"print(Object.isFrozen(Object.seal(String.prototype)));"#,
];

/// Functions that read characters or cut a string, over positions of every kind. A position is an integer, truncated,
/// however far out.
const STRING_READ: &[&str] = &[
    r#"var s = 'hello'; S(s.charAt(1), s.charAt(9), s.charAt(-1), s.charAt(), s.charCodeAt(0), s.charCodeAt(9), s.charCodeAt(), s.codePointAt(0), s.codePointAt(9), s.codePointAt(), s.at(0), s.at(-1), s.at(9), s.at(-9), s.at(-5), s.at(-6), s.at()); S('abcdef'.slice(1, 3), 'abcdef'.slice(-2), 'abcdef'.slice(4, 2), 'abcdef'.slice(), 'abcdef'.substring(3, 1), 'abcdef'.substring(-5, 2), 'abcdef'.substring(), 'abcdef'.substr(-3, 2), 'abcdef'.substr(2, -1), 'abcdef'.substr(9), 'abcdef'.substr());"#,
    r#"var ps = [undefined, null, NaN, 0, -0, 1, 2, 3, 1.9, -0.9, -1, -2, -3, -4, -1.5, Infinity, -Infinity, 2147483647, 2147483648, -2147483648, -2147483649, 4294967295, 4294967296, 4294967297, -4294967295, 9007199254740991, 9007199254740992, -9007199254740992, 1e21, 1e300, 5e-324, '1', ' 2 ', '', 'x', '0x2', true, false, [1], [], {}]; var ss = ['abc', '', 'a\u00e9\u4e00']; for (var i = 0; i < ss.length; i++) { var s = ss[i], a = [], b = [], c = [], d = [], e = [], f = [], g = []; for (var j = 0; j < ps.length; j++) { var p = ps[j]; a.push(s.charAt(p)); b.push(s.charCodeAt(p)); c.push(s.codePointAt(p)); d.push(s.at(p)); e.push(s.slice(p)); f.push(s.substring(p)); g.push(s.substr(p)); } print(a.join('|')); print(b.join('|')); print(c.join('|')); print(d.join('|')); print(e.join('|')); print(f.join('|')); print(g.join('|')); }"#,
    r#"var ps = [undefined, null, NaN, 0, 1, 2, 5, -1, -2, -9, 1.9, Infinity, -Infinity, 2147483648, -4294967297, 9007199254740993, '3']; var s = 'abcde'; for (var i = 0; i < ps.length; i++) { var a = [], b = [], c = []; for (var j = 0; j < ps.length; j++) { a.push(s.slice(ps[i], ps[j])); b.push(s.substring(ps[i], ps[j])); c.push(s.substr(ps[i], ps[j])); } print(a.join('|')); print(b.join('|')); print(c.join('|')); }"#,
    r#"var s = 'a\ud83d\ude00\ud83d\ude00\ude00z'; for (var i = 0; i <= s.length; i++) S(i, s.charAt(i), s.at(i), s.charCodeAt(i), s.codePointAt(i), s.slice(i, i + 2), s.substring(i), s.substr(i, 1)); S('\ud83d'.codePointAt(0), '\ud83d\ud83d'.codePointAt(0), '\ude00\ud83d'.codePointAt(0), '\udbff\udfff'.codePointAt(0), '\ud800\udc00'.codePointAt(0), '\ud83da'.codePointAt(0), 'a\ud83d'.slice(-1) + '\ude00b'.slice(0, 1));"#,
    // A piece of a string is the same as one written out: a key, an equal, a number.
    r#"var s = 'xlengthx12xé日y', o = {length: 1, 12: 2, 'é': 3, '日': 4}; print(o[s.slice(1, 7)], o[s.substring(8, 10)], o[s.slice(11, 12)], o[s.at(12)], s.slice(1, 7) === 'length', +s.slice(8, 10) + 1, s.slice(8, 10) == 12, s.slice(11, 12) === '\u00e9', s.slice(12, 13) + s.slice(0, 1) === '日x', s.slice(3, 3) === '', s.slice(0) === s, [1, 2, 3][s.substr(8, 1)]); switch (s.slice(1, 7)) { case 'length': print('found'); break; default: print('not found'); }"#,
    r#"S('ab'.concat('cd', 1, null, undefined, [2, 3], {}, true), 'a'.concat(), ''.concat('', ''), 'a'.concat('é'), 'é'.concat('日'), '\ud83d'.concat('\ude00'), '\ud83d'.concat('\ude00').codePointAt(0), 'a'.concat(new String('b')), 'x'.concat(-0, 1e21, NaN), T(function () { return 'a'.concat('b', Symbol()); })); print(T(function () { return 'a'.concat(L('a', 'x'), {toString: function () { throw 'stop'; }}, L('c', 'z')); }), log.join(' '));"#,
    r#"S('ab'.repeat(3), 'ab'.repeat(0), ''.repeat(5), 'ab'.repeat(2.9), 'ab'.repeat('2'), 'ab'.repeat(), 'ab'.repeat(NaN), 'ab'.repeat(null), 'ab'.repeat(true), 'ab'.repeat(-0.9), 'é'.repeat(2), '\ud83d\ude00'.repeat(2), '\ude00\ud83d'.repeat(2), 'a'.repeat(17), 'abc'.repeat(7), 'x'.repeat([2])); print(''.repeat(2147483648).length, ''.repeat(9007199254740992).length, ''.repeat(1e300).length); var bad = [-1, -Infinity, Infinity, -1e300, '-2', -1.5, 1e300, 4294967296, 9007199254740991, Symbol()], r = []; for (var i = 0; i < bad.length; i++) r.push(T(function () { return 'a'.repeat(bad[i]); })); for (i = 0; i < 6; i++) r.push(T(function () { return ''.repeat(bad[i]); })); print(r.join(' '));"#,
    r#"S('a'.padStart(3), 'a'.padEnd(3), 'a'.padStart(5, 'xy'), 'a'.padEnd(5, 'xy'), 'abc'.padStart(2), 'abc'.padEnd(3, 'x'), 'a'.padStart(4, ''), 'a'.padEnd(4, ''), '5'.padStart(3, 0), 'a'.padEnd(3, undefined), 'a'.padEnd(6, null), 'a'.padStart(3, 'é'), 'é'.padEnd(3, '日'), 'a'.padEnd(2, '\ud83d\ude00'), 'a'.padEnd(4, '\ud83d\ude00'), 'a'.padStart(2, '\ud83d\ude00'), ''.padStart(3, 'ab'), ''.padStart(0, 'ab'), 'a'.padStart(), 'a'.padStart(NaN, 'x'), 'a'.padStart(-5, 'x'), 'a'.padStart(-Infinity), 'a'.padStart('3', 'x'), 'a'.padStart(2.9, 'x'), 'a'.padEnd(5, {}), 'a'.padEnd(4, [1, 2]), 'a'.padEnd(20, 'abc'), 'a'.padStart(20, 'abc')); print(T(function () { return 'a'.padStart(Infinity, ''); }), T(function () { return 'a'.padEnd(1e300, ''); }), T(function () { return 'a'.padStart(3, Symbol()); }), T(function () { return 'abc'.padStart(3, Symbol()); }), T(function () { return 'a'.padStart(Symbol()); }));"#,
    // Which characters are white space. (All 65536 units, asked of Chrome once, give these 25.)
    r#"var r = []; var near = [0, 256, 0x167e, 0x1684, 0x180d, 0x1810, 0x1ffe, 0x2070, 0x2ffe, 0x3004, 0xfefd, 0xff01]; for (var k = 0; k < near.length; k += 2) for (var c = near[k]; c < near[k + 1]; c++) if (String.fromCharCode(c).trim().length === 0) r.push(c); print(r.join(' ')); var all = String.fromCharCode.apply(null, r); print(all.length, (all + 'x' + all).trim(), (all + 'x' + all).trimStart().length, (all + 'x' + all).trimEnd().length, all.trim().length, all.trimStart().length, all.trimEnd().length);"#,
    r#"S('  a b \t\n'.trim(), '  a b '.trimStart(), '  a b '.trimEnd(), 'ab'.trim(), ''.trim(), ' '.trim(), ' '.trimStart(), ' '.trimEnd(), '\u00a0a\ufeff'.trim(), ' é '.trim(), ' 日 '.trim(), '\u200ba\u200b'.trim(), '\u180ea'.trim(), '\u0085a'.trim(), '\u0000 a'.trim(), ' \ud83d '.trim(), '\u3000日\u2028'.trimEnd(), '\r\n\v\f x'.trimStart(), new String(' w ').trim(), 'a '.trimStart(), ' a'.trimEnd(), String.prototype.trim.call(12), String.prototype.trimLeft.call([' a', 'b ']), String.prototype.trimRight.call(true));"#,
    // `this` is anything that has a string form.
    r#"var p = String.prototype; S(p.slice.call(12345, 1, 3), p.trim.call(true), p.concat.call([1, 2], 3), p.charAt.call({toString: function () { return 'obj'; }}, 1), p.padStart.call(7, 3, '0'), p.repeat.call(false, 2), p.at.call(-1.5, 0), p.charCodeAt.call([], 0), p.codePointAt.call([[]], 0), p.substring.call({}, 1, 4), p.substr.call(function f() {}.name, 0), p.trim.call(new String(' q ')), p.concat.call(Object('x'), Object('y')), p.slice.call({toString: function () { return {}; }, valueOf: function () { return 'vo'; }}, 0), p.slice.call({[Symbol.toPrimitive]: function (h) { return h; }}, 0)); var names = ['at', 'charAt', 'charCodeAt', 'codePointAt', 'concat', 'endsWith', 'includes', 'indexOf', 'lastIndexOf', 'padEnd', 'padStart', 'repeat', 'replace', 'replaceAll', 'slice', 'split', 'substr', 'substring', 'startsWith', 'trim', 'trimStart', 'trimLeft', 'trimEnd', 'trimRight'], r = []; for (var i = 0; i < names.length; i++) { r.push(names[i] + ':' + T(function () { return p[names[i]].call(null); }) + ',' + T(function () { return p[names[i]].call(undefined); }) + ',' + T(function () { return p[names[i]].call(Symbol('t')); }) + ',' + T(function () { return p[names[i]].call(Object.create(null)); }) + ',' + T(function () { return p[names[i]].call(-12.5); })); } print(r.join(' '));"#,
    // One byte or two for each unit is not something a program can see.
    r#"var one = 'ab\u00e9\u00ff', two = one + '\u0100', cut = two.slice(0, 4); print(one === cut, cut.length, cut === 'abéÿ', {[one]: 1}[cut], cut.indexOf('\u00ff'), one.indexOf(two.slice(2, 4)), cut.split('b')[1] === one.slice(2), one < cut, one + cut === cut + one, [cut].indexOf(one), cut.trim() === one.trim(), cut.replace('b', '') === one.replace('b', ''), cut.concat(one) === one.concat(cut), cut.padEnd(5, '\u0100') === two, two.replace('\u0100', '') === one, two.startsWith(one), two.lastIndexOf(cut), (cut + '1').slice(4) === '1');"#,
    r#"S('a\ud800b'.isWellFormed(), 'ab'.isWellFormed(), ''.isWellFormed(), 'é日'.isWellFormed(), '\ud83d\ude00'.isWellFormed(), '\ude00\ud83d'.isWellFormed(), '\ud83d'.isWellFormed(), '\ud83d\ud83d\ude00'.isWellFormed(), '\ud83d\ude00\ude00'.isWellFormed(), String.prototype.isWellFormed.call(12), String.prototype.isWellFormed.call(['\ud800'])); S('a\ud800b'.toWellFormed(), 'ab'.toWellFormed(), ''.toWellFormed(), 'é日'.toWellFormed(), '\ud83d\ude00'.toWellFormed(), '\ude00\ud83d'.toWellFormed(), '\ud83d'.toWellFormed(), '\ud83d\ud83d\ude00'.toWellFormed(), '\ud83d\ude00\ude00x'.toWellFormed(), '\ufffd'.toWellFormed(), String.prototype.toWellFormed.call(12));"#,
    r#"var p = String.prototype; var names = ['anchor', 'big', 'blink', 'bold', 'fontcolor', 'fontsize', 'fixed', 'isWellFormed', 'italics', 'link', 'small', 'strike', 'sub', 'sup', 'toWellFormed', 'toLowerCase', 'toUpperCase'], r = []; for (var i = 0; i < names.length; i++) { r.push(names[i] + ':' + T(function () { return p[names[i]].call(null); }) + ',' + T(function () { return p[names[i]].call(undefined); }) + ',' + T(function () { return p[names[i]].call(Symbol('t')); }) + ',' + T(function () { return p[names[i]].call(Object.create(null)); }) + ',' + T(function () { return p[names[i]].call(-12.5); })); } print(r.join(' '));"#,
];

/// Looking for a string in another.
const STRING_SEARCH: &[&str] = &[
    r#"var s = 'abcabc'; S(s.indexOf('c'), s.indexOf('c', 3), s.indexOf('c', -5), s.indexOf(''), s.indexOf('', 99), s.indexOf('', 3), s.indexOf('x'), s.indexOf('abc', 1), s.indexOf('abcabc'), s.indexOf('abcabca'), s.lastIndexOf('c'), s.lastIndexOf('c', 4), s.lastIndexOf('c', -1), s.lastIndexOf('a', -1), s.lastIndexOf(''), s.lastIndexOf('', 2), s.lastIndexOf('a', NaN), s.lastIndexOf('abc', 2), s.lastIndexOf('abc', 3), s.lastIndexOf('abcabca'), s.includes('bca'), s.includes('bca', 2), s.includes(''), s.includes('', 9), s.startsWith('abc'), s.startsWith('abc', 3), s.startsWith('abc', 4), s.startsWith(''), s.startsWith('', 9), s.endsWith('abc'), s.endsWith('abc', 3), s.endsWith('abc', 2), s.endsWith(''), s.endsWith('', 0), s.endsWith('abcabca')); S('undefined'.indexOf(), 'undefined'.lastIndexOf(), 'undefined'.includes(), 'undefined'.startsWith(), 'undefined'.endsWith(), 'null'.includes(null), 's1'.indexOf(1), 'a,b'.indexOf(['a', 'b']), 'x[object Object]'.indexOf({}), ''.indexOf(''), ''.lastIndexOf(''), ''.indexOf('a'), ''.includes(''), ''.startsWith(''), ''.endsWith(''));"#,
    r#"var ps = [undefined, null, NaN, 0, -0, 1, 2, 3, 4, 5, 1.9, -0.9, -1, -2, Infinity, -Infinity, 2147483647, 2147483648, -2147483649, 4294967296, 4294967297, 9007199254740992, -9007199254740992, 1e300, '1', '', 'x', true, [2], {}]; var ns = ['a', 'ab', '', 'ba', 'z']; for (var i = 0; i < ns.length; i++) { var s = 'abab', n = ns[i], a = [], b = [], c = [], d = [], e = []; for (var j = 0; j < ps.length; j++) { var p = ps[j]; a.push(s.indexOf(n, p)); b.push(s.lastIndexOf(n, p)); c.push(+s.includes(n, p)); d.push(+s.startsWith(n, p)); e.push(+s.endsWith(n, p)); } print(a.join(' ')); print(b.join(' ')); print(c.join('')); print(d.join('')); print(e.join('')); }"#,
    r#"var e = '\ud83d\ude00', s = 'x' + e + e; S(s.indexOf('\ude00'), s.indexOf('\ud83d'), s.lastIndexOf('\ud83d'), s.indexOf('\ude00\ud83d'), s.includes('\ud83d'), s.startsWith('\ud83d', 1), s.endsWith('\ude00'), 'aé'.indexOf('é'), 'aé'.indexOf('日'), 'a日'.indexOf('a'), 'a日é'.indexOf('é'), 'a日'.indexOf('日'), 'abc'.lastIndexOf('日'), '日本日本'.lastIndexOf('日本'), '日本日本'.indexOf('本日'), 'aaaé'.indexOf('aé'), '\u0161'.indexOf('a'), 'a'.indexOf('\u0161'), '\u6161a'.indexOf('aa'), 'é'.startsWith('e'), 'e\u0301'.startsWith('e'), 'é'.includes('\u0301'));"#,
    // An object with a true `Symbol.match` is taken for a regular expression and refused, before it is converted.
    r#"function R(m, s) { return {[Symbol.match]: m, toString: function () { log.push('s'); return s; }}; } var names = ['includes', 'startsWith', 'endsWith'], ms = [true, false, undefined, null, 0, '', 'yes', {}]; for (var i = 0; i < 3; i++) { var r = []; for (var j = 0; j < ms.length; j++) r.push(T(function () { return 'abc'[names[i]](R(ms[j], names[i] === 'endsWith' ? 'c' : 'a')); })); print(names[i], r.join(' '), log.length); log = []; } print('abc'.indexOf(R(true, 'b')), 'abc'.lastIndexOf(R(true, 'c')), T(function () { return 'a'.includes({get [Symbol.match]() { throw 'got'; }}); }), T(function () { return 'a'.includes(Symbol()); }), T(function () { return 'a'.indexOf(Symbol()); })); String.prototype[Symbol.match] = true; print('abc'.includes('b'), 'abc'.startsWith('a')); delete String.prototype[Symbol.match];"#,
    // Texts that repeat, where a match nearly succeeds again and again.
    r#"function rep(s, n) { var r = ''; while (n-- > 0) r += s; return r; } var h = rep('a', 40) + 'b' + rep('a', 40), r = []; for (var n = 1; n < 42; n += 4) r.push(h.indexOf(rep('a', n) + 'b'), h.indexOf('b' + rep('a', n)), h.lastIndexOf(rep('a', n) + 'b'), h.lastIndexOf('b' + rep('a', n)), h.lastIndexOf(rep('a', n)), h.split(rep('a', n)).length); print(r.join(' ')); var f = ['a', 'b']; while (f.length < 12) f.push(f[f.length - 1] + f[f.length - 2]); r = []; for (var i = 2; i < 11; i++) for (var j = 1; j < 12; j++) r.push(f[11].indexOf(f[i], j * 7), f[11].lastIndexOf(f[i], j * 11)); print(r.join(' '));"#,
];

/// The same, over texts made by a formula: short alphabets, so that partial matches are frequent; needles shorter and
/// longer than any one method of searching is for; units of one byte and of two.
const STRING_GENERATED: &[&str] = &[
    r#"var x = 1; function n(k) { x = (x * 1103515245 + 12345) % 2147483648; return Math.floor(x / 65536) % k; } function text(a, k) { var r = ''; while (k-- > 0) r += a[n(a.length)]; return r; } for (var round = 0; round < 30; round++) { var a = ['ab', 'aé', 'a日', 'éÿ日'][n(4)], s = text(a, n(60)), r = [s.length]; for (var i = 0; i < 6; i++) { var t = text(a, n(5)), p = n(70) - 5; r.push(s.indexOf(t, p), s.lastIndexOf(t, p), s.indexOf(t), s.lastIndexOf(t), +s.includes(t, p), +s.startsWith(t, p), +s.endsWith(t, p), s.split(t).length, s.split(t, p).length); } print(r.join(' ')); }"#,
    r#"var x = 7; function n(k) { x = (x * 1103515245 + 12345) % 2147483648; return Math.floor(x / 65536) % k; } function text(a, k) { var r = ''; while (k-- > 0) r += a[n(a.length)]; return r; } for (var round = 0; round < 20; round++) { var s = text('ab', 300), r = []; if (round % 3 === 1) s += '日'; for (var i = 0; i < 8; i++) { var from = n(280), t = s.slice(from, from + 1 + n(100)); if (n(3) === 0) t = t.slice(0, -1) + (t.slice(-1) === 'a' ? 'b' : 'a'); r.push(t.length, s.indexOf(t), s.lastIndexOf(t), s.indexOf(t, from), s.indexOf(t, from + 1), s.lastIndexOf(t, from - 1)); } print(r.join(' ')); }"#,
    r#"var x = 3; function n(k) { x = (x * 1103515245 + 12345) % 2147483648; return Math.floor(x / 65536) % k; } function text(a, k) { var r = ''; while (k-- > 0) r += a[n(a.length)]; return r; } for (var round = 0; round < 60; round++) { var a = ['ab', 'ab ', 'a日$', '$&'][n(4)], s = text(a, n(14)), t = text(a, n(3)), by = text("$&'`1<>x", n(5)); S(s, t, by, s.replace(t, by), s.replaceAll(t, by), s.split(t), s.split(t, n(4)), s.slice(n(8) - 4, n(20) - 5), s.trim().length); }"#,
];

/// `split`, `replace` and `replaceAll` with a string to look for.
const STRING_SPLIT_AND_REPLACE: &[&str] = &[
    r#"S('a,b,,c'.split(','), ',a,'.split(','), 'abc'.split(''), 'abc'.split(), 'abc'.split(undefined), ''.split(''), ''.split(','), ''.split(), 'abc'.split('abc'), 'abc'.split('abcd'), 'a1b1c'.split(1), 'anullb'.split(null), 'aXXbXXc'.split('XX'), 'aXXXb'.split('XX'), 'aaaa'.split('aa'), 'a\ud83d\ude00b'.split(''), 'a\ud83d\ude00b'.split('\ude00'), 'é日é'.split('é'), 'aéb'.split('日'), 'a b  c'.split(' '), 'a,b'.split([',']), 'a,b'.split(new String(',')), 'x'.split('x'));"#,
    r#"var ls = [undefined, null, 0, -0, 1, 2, 3, 9, -1, 1.9, NaN, Infinity, -Infinity, 4294967295, 4294967296, 4294967297, -4294967295, 2147483648, '2', 'x', true, [], {}], r = []; for (var i = 0; i < ls.length; i++) r.push('a,b,c'.split(',', ls[i]).join('|') + '/' + 'abc'.split('', ls[i]).join('|') + '/' + 'abc'.split(undefined, ls[i]).length + '/' + ''.split('', ls[i]).length + '/' + ''.split(',', ls[i]).length + '/' + 'abc'.split('z', ls[i]).length); print(r.join(' ')); print(T(function () { return 'a'.split(',', Symbol()); }), T(function () { return 'a'.split(Symbol()); }), T(function () { return 'a'.split(Symbol(), 0); }));"#,
    r#"var a = 'a,b'.split(','); print(Array.isArray(a), Object.getPrototypeOf(a) === Array.prototype, a.length, Object.getOwnPropertyNames(a).join(' ')); a.push('c'); a[0] = 'z'; print(a.join('|'), 'a,b'.split(',').join('|'), 'a,b'.split(',') === 'a,b'.split(',')); var b = 'abc'.split(''); b[0] = 'X'; b.length = 2; print('abc'.split('').join('|'), b.join('|')); var d = Object.getOwnPropertyDescriptor('p,q'.split(','), 1); print(d.value, d.writable, d.enumerable, d.configurable); Object.defineProperty(Array.prototype, 0, {set: function () { print('not called'); }, configurable: true}); print('m-n'.split('-').length); delete Array.prototype[0];"#,
    r#"S('a-b-c'.replace('-', '+'), 'a-b-c'.replaceAll('-', '+'), 'a-b'.replace('-', ''), 'abc'.replace('x', 'y'), 'abc'.replaceAll('x', 'y'), 'abc'.replace('', '_'), 'abc'.replaceAll('', '_'), ''.replace('', 'x'), ''.replaceAll('', 'x'), ''.replace('a', 'x'), 'aaa'.replaceAll('aa', 'b'), 'aaaa'.replaceAll('aa', 'b'), 'aaa'.replaceAll('a', 'aa'), 'x'.replace('x', undefined), 'x'.replace('x'), 'undefined'.replace(), 'undefined!'.replace(undefined, 'u'), 'x'.replace('x', null), 'x1x1'.replaceAll(1, 2), 'a\ud83d\ude00b'.replace('\ude00', '-'), 'a\ud83d\ude00b'.replaceAll('', '.'), 'é'.replace('é', '日'), 'a日'.replace('日', 'b'), 'aéa'.replaceAll('a', 'é'), 'abc'.replace('abc', ''), 'abc'.replaceAll('abc', ''), 'a.b.c'.replaceAll('.', ''), 'a'.replace('ab', 'x'), T(function () { return 'a'.replace('a', Symbol()); }), T(function () { return 'a'.replace(Symbol(), 'a'); }));"#,
    // What `$` stands for where nothing was captured.
    r#"var ts = ['$$', '$&', '$`', "$'", '$1', '$0', '$01', '$10', '$<n>', '$<', '$', '$$$', '$$&', '$&$&', "[$`|$&|$']", 'x$', '$x', '$ $', '$$1', '&$', '日$&', '$日', '$\ud83d', '$$$$$', '$$$&', "$'$`"]; for (var i = 0; i < ts.length; i++) S(ts[i], 'abcbd'.replace('b', ts[i]), 'abcbd'.replaceAll('b', ts[i]), 'ab'.replace('', ts[i]), 'ab'.replaceAll('', ts[i]), 'ab'.replace('ab', ts[i]), 'ab'.replace('z', ts[i]));"#,
    r#"function f() { var r = []; for (var i = 0; i < arguments.length; i++) r.push(typeof arguments[i] + ':' + arguments[i]); return '(' + r.join() + ')'; } S('abcb'.replace('b', f), 'abcb'.replaceAll('b', f), 'ab'.replaceAll('', f), 'ab'.replace('z', f), 'ab'.replaceAll('z', f), ''.replaceAll('', f)); S('abc'.replace('b', function () { return '$&$$'; }), 'abc'.replace('b', function () {}), 'abc'.replace('b', function () { return null; }), 'abc'.replace('b', function () { return {toString: function () { return 'obj'; }}; }), 'abab'.replaceAll('a', (function () { var n = 0; return function () { return ++n; }; })()), T(function () { return 'abc'.replace('b', function () { return Symbol(); }); }), T(function () { return 'abc'.replace('b', function () { throw 'stop'; }); }), 'abc'.replace('b', class { static toString() { return 'not called'; } }.toString)); (function () { 'use strict'; 'a'.replace('a', function () { print(this, arguments.length); }); })(); 'a'.replace('a', function () { print(this === globalThis); }); print(T(function () { return 'a'.replace('a', class {}); }));"#,
    r#"var s = 'a-a-a', seen = []; print(s.replaceAll('a', function (m, at, whole) { seen.push(at); s = 'changed'; return at === 2 ? s.replaceAll('a', 'A').replace('g', whole) : m.repeat(2); }), seen.join()); var n = 0; print(T(function () { return 'xxxxx'.replaceAll('x', function (m, i) { n++; if (i === 2) throw 'at ' + i; return ''; }); }), n); print('aXbX'.replaceAll('X', function (m, i, w) { return w.slice(0, i).repeat(2); }));"#,
    // An object that says how it replaces, splits, matches or searches is asked first, and is given what was given.
    r#"function show() { var r = [typeof this, this === o]; for (var i = 0; i < arguments.length; i++) r.push(typeof arguments[i] + ':' + String(arguments[i])); return r.join(); } var o = {[Symbol.replace]: show, [Symbol.split]: show, [Symbol.match]: show, [Symbol.search]: show, [Symbol.matchAll]: show, flags: 'g', toString: function () { return 'never'; }}; print('s'.replace(o, 1, 2)); print('s'.replace(o)); print('s'.replaceAll(o, 'r')); print('s'.split(o, 3)); print('s'.split(o)); print('s'.match(o)); print('s'.search(o)); print('s'.matchAll(o)); print(String.prototype.replace.call(5, o, 'r')); print(String.prototype.split.call({toString: function () { return 'not converted'; }}, o, 'r')); print(String.prototype.match.call(true, o)); o = {[Symbol.replace]: function () { return this; }, [Symbol.split]: function () { return 5; }}; print('s'.replace(o) === o, 's'.split(o));"#,
    r#"var ks = ['replace', 'split'], vs = [undefined, null, 5, 'f', {}, true, 0, '']; for (var k = 0; k < 2; k++) { var r = []; for (var i = 0; i < vs.length; i++) { var o = {toString: function () { return 'b'; }}; o[Symbol[ks[k]]] = vs[i]; r.push(T(function () { return 'abc'[ks[k]](o, k ? undefined : 'X'); })); } print(ks[k], r.join(' ')); } vs = [5, 'f', {}, true, 0, '']; ks = ['match', 'search', 'matchAll']; for (k = 0; k < 3; k++) { r = []; for (i = 0; i < vs.length; i++) { o = {flags: 'g'}; o[Symbol[ks[k]]] = vs[i]; if (k === 0 || i > 0) r.push(T(function () { return 'abc'[ks[k]](o); })); } print(ks[k], r.join(' ')); } print(T(function () { return 'a'.replace({get [Symbol.replace]() { throw 'got'; }}); }), T(function () { return 'a'.split({get [Symbol.split]() { throw 'got'; }}); }), T(function () { return 'a'.search({get [Symbol.search]() { throw 'got'; }}); }));"#,
    // A primitive is not asked.
    r#"var ks = ['replace', 'split'], ps = [String.prototype, Object.getPrototypeOf(5), Boolean.prototype], vs = ['b', 1, true]; for (var i = 0; i < 3; i++) for (var k = 0; k < 2; k++) ps[i][Symbol[ks[k]]] = function () { return 'asked'; }; var r = []; for (i = 0; i < 3; i++) r.push('ab1true'.replace(vs[i], '-'), 'ab1true'.replaceAll(vs[i], '-'), 'ab1true'.split(vs[i]).toString()); print(r.join(' ')); r = []; for (i = 0; i < 3; i++) r.push('ab1true'.replace(Object(vs[i]), '-'), 'ab1true'.split(Object(vs[i])).toString()); print(r.join(' '));"#,
    r#"function A(m, f) { var o = {toString: function () { log.push('string'); return 'b'; }}; Object.defineProperty(o, Symbol.match, {get: function () { log.push('match'); return m; }}); Object.defineProperty(o, 'flags', {get: function () { log.push('flags'); return f; }}); Object.defineProperty(o, Symbol.replace, {get: function () { log.push('replace'); return undefined; }}); return o; } var ms = [true, false, undefined, null, 1], fs = ['g', 'i', '', undefined, null, 'ig', {toString: function () { log.push('flags.s'); return 'g'; }}]; for (var i = 0; i < ms.length; i++) for (var j = 0; j < fs.length; j++) { log = []; print(i, j, T(function () { return 'abcb'.replaceAll(A(ms[i], fs[j]), 'X'); }), log.join(' ')); } log = []; print(T(function () { return 'abcb'.replace(A(true, ''), 'X'); }), log.join(' ')); print(T(function () { return 'a'.matchAll({[Symbol.match]: true, flags: 'i', [Symbol.matchAll]: function () { return 'all'; }}); }), T(function () { return 'a'.matchAll({[Symbol.match]: true, flags: 'xgx', [Symbol.matchAll]: function () { return 'all'; }}); }), T(function () { return 'a'.matchAll({[Symbol.match]: false, [Symbol.matchAll]: function () { return 'all'; }}); }), T(function () { return 'a'.matchAll({[Symbol.match]: true, [Symbol.matchAll]: function () { return 'all'; }}); }));"#,
    // Only an object is asked for a method of its own, whatever the prototypes of the others have.
    r#"var ps = [String.prototype, Object.getPrototypeOf(1), Boolean.prototype], vs = [',', 1, true], ks = [Symbol.split, Symbol.replace, Symbol.match]; for (var i = 0; i < 3; i++) for (var k = 0; k < 3; k++) Object.defineProperty(ps[i], ks[k], {get: function () { log.push('asked'); return function () { return 'its own'; }; }}); for (i = 0; i < 3; i++) S('a,1true'.split(vs[i]), 'a,1true'.replace(vs[i], 'z'), 'a,1true'.replaceAll(vs[i], 'z')); S('a,b'.split(new String(',')), 'a,b'.replace(new String(','), 'z')); print(log.join(' '));"#,
];

/// What is converted, and when.
const STRING_ORDER: &[&str] = &[
    r#"var p = String.prototype, t = L('this', 'abcdef'); function O(f) { log = []; var r = T(f); print(r, log.join(' ')); } O(function () { return p.at.call(t, L('a', 1)); }); O(function () { return p.charAt.call(t, L('a', 1)); }); O(function () { return p.charCodeAt.call(t, L('a', 1)); }); O(function () { return p.codePointAt.call(t, L('a', 1)); }); O(function () { return p.slice.call(t, L('a', 1), L('b', 3)); }); O(function () { return p.substring.call(t, L('a', 1), L('b', 3)); }); O(function () { return p.substr.call(t, L('a', 1), L('b', 3)); }); O(function () { return p.concat.call(t, L('a', 1), L('b', 3)); }); O(function () { return p.repeat.call(t, L('a', 2)); }); O(function () { return p.padStart.call(t, L('a', 9), L('b', 'x')); }); O(function () { return p.padEnd.call(t, L('a', 9), L('b', 'x')); }); O(function () { return p.padStart.call(t, L('a', 2), L('b', 'x')); }); O(function () { return p.trim.call(t, L('a', 1)); });"#,
    r#"var p = String.prototype, t = L('this', 'abcdef'); function O(f) { log = []; var r = T(f); print(r, log.join(' ')); } O(function () { return p.indexOf.call(t, L('a', 'c'), L('b', 1)); }); O(function () { return p.lastIndexOf.call(t, L('a', 'c'), L('b', 9)); }); O(function () { return p.includes.call(t, L('a', 'c'), L('b', 1)); }); O(function () { return p.startsWith.call(t, L('a', 'c'), L('b', 2)); }); O(function () { return p.endsWith.call(t, L('a', 'c'), L('b', 3)); }); O(function () { return p.split.call(t, L('a', 'c'), L('b', 3)); }); O(function () { return p.split.call(t, L('a', 'c'), L('b', 0)); }); O(function () { return p.replace.call(t, L('a', 'c'), L('b', 'X')); }); O(function () { return p.replace.call(t, L('a', 'z'), L('b', 'X')); }); O(function () { return p.replaceAll.call(t, L('a', 'c'), L('b', 'X')); }); O(function () { return p.replaceAll.call(t, L('a', 'z'), L('b', 'X')); }); O(function () { return p.replace.call(t, L('a', 'c'), function () { log.push('called'); return L('r', 'Y'); }); }); O(function () { return p.replaceAll.call('aXbXc', 'X', function () { log.push('called'); return L('r', 'Y'); }); }); O(function () { return p.lastIndexOf.call(t, L('a', 'toolongneedle'), L('b', 1)); }); O(function () { return p.indexOf.call('', L('a', 'x'), L('b', 1)); });"#,
    // `this` is refused or fails before any argument is looked at; one argument's failure hides the next.
    r#"var p = String.prototype; function bad(n) { return {toString: function () { log.push(n); throw n; }, valueOf: function () { log.push(n); throw n; }}; } var names = ['at', 'charAt', 'charCodeAt', 'codePointAt', 'concat', 'endsWith', 'includes', 'indexOf', 'lastIndexOf', 'padEnd', 'padStart', 'repeat', 'replace', 'replaceAll', 'slice', 'split', 'startsWith', 'substr', 'substring']; for (var i = 0; i < names.length; i++) { var f = p[names[i]], r = []; log = []; r.push(T(function () { return f.call(null, bad('a'), bad('b')); }), T(function () { return f.call(bad('t'), bad('a'), bad('b')); }), T(function () { return f.call('abc', bad('a'), bad('b')); }), T(function () { return f.call('abc', 1, bad('b')); }), T(function () { return f.call(Symbol(), bad('a'), bad('b')); })); print(names[i], r.join(' '), '/', log.join(' ')); }"#,
    r#"function R(m) { return {get [Symbol.match]() { log.push('match'); return m; }, get [Symbol.replace]() { log.push('replace'); }, get [Symbol.split]() { log.push('split'); }, get [Symbol.search]() { log.push('search'); return function () { return 'searched'; }; }, get [Symbol.matchAll]() { log.push('matchAll'); return function () { return 'all'; }; }, get flags() { log.push('flags'); return 'g'; }, toString: function () { log.push('a.s'); return 'c'; }}; } var p = String.prototype, t = L('this', 'abc'), names = ['includes', 'startsWith', 'endsWith', 'indexOf', 'replace', 'replaceAll', 'split', 'search', 'matchAll']; for (var i = 0; i < names.length; i++) for (var j = 0; j < 2; j++) { log = []; var r = T(function () { return p[names[i]].call(t, R(j === 1), L('b', 1)); }); print(names[i], j, r, log.join(' ')); }"#,
    r#"function N(v) { return {[Symbol.toPrimitive]: function (h) { log.push(h); return v; }}; } var p = String.prototype; p.slice.call(N('abc'), N(1), N(2)); p.indexOf.call(N('abc'), N('b'), N(0)); p.padEnd.call(N('abc'), N(5), N('x')); p.split.call(N('abc'), N('b'), N(2)); p.replace.call(N('abc'), N('b'), N('x')); String(N('x')); new String(N('x')); String.fromCharCode(N(65)); String.fromCodePoint(N(65)); p.at.call(N('abc'), N(1)); p.concat.call(N('a'), N('b')); p.repeat.call(N('a'), N(1)); print(log.join(' '));"#,
    r#"var p = String.prototype, t = L('this', 'abcdef'); function O(f) { log = []; var r = T(f); print(r, log.join(' ')); } O(function () { return p.anchor.call(t, L('a', 1), L('b', 1)); }); O(function () { return p.big.call(t, L('a', 1)); }); O(function () { return p.toUpperCase.call(t, L('a', 1)); });"#,
    r#"var p = String.prototype; function bad(n) { return {toString: function () { log.push(n); throw n; }, valueOf: function () { log.push(n); throw n; }}; } var names = ['anchor', 'fontsize', 'localeCompare', 'normalize']; for (var i = 0; i < names.length; i++) { var f = p[names[i]], r = []; log = []; r.push(T(function () { return f.call(null, bad('a'), bad('b')); }), T(function () { return f.call(bad('t'), bad('a'), bad('b')); }), T(function () { return f.call('abc', bad('a'), bad('b')); }), i === 2 ? 'stops' : T(function () { return f.call('abc', 1, bad('b')); }), T(function () { return f.call(Symbol(), bad('a'), bad('b')); })); print(names[i], r.join(' '), '/', log.join(' ')); }"#,
    r#"function N(v) { return {[Symbol.toPrimitive]: function (h) { log.push(h); return v; }}; } var p = String.prototype; p.link.call(N('a'), N('b')); p.toUpperCase.call(N('a')); p.localeCompare.call(N('1'), N('2')); p.normalize.call(N('a'), N('NFC')); p[Symbol.iterator].call(N('a')); print(log.join(' '));"#,
];

/// What the errors say, where nothing of the program is quoted in it.
const STRING_ERRORS: &[&str] = &[
    r#"var p = String.prototype, names = ['at', 'charAt', 'charCodeAt', 'codePointAt', 'concat', 'endsWith', 'includes', 'indexOf', 'lastIndexOf', 'match', 'matchAll', 'padEnd', 'padStart', 'repeat', 'replace', 'replaceAll', 'search', 'slice', 'split', 'substr', 'substring', 'startsWith', 'toString', 'trim', 'trimStart', 'trimLeft', 'trimEnd', 'trimRight', 'valueOf']; for (var i = 0; i < names.length; i++) { E(function () { return p[names[i]].call(null); }); E(function () { return p[names[i]].call(undefined, 'x'); }); }"#,
    r#"E(function () { return String.prototype.toString.call(1); }); E(function () { return String.prototype.valueOf.call({}); }); E(function () { return 'a'.repeat(-1); }); E(function () { return 'a'.repeat(Infinity); }); E(function () { return 'a'.repeat(-1.5); }); E(function () { return 'a'.repeat('-7'); }); E(function () { return ''.repeat(-Infinity); }); E(function () { return 'a'.repeat(536870889); }); E(function () { return 'a'.repeat(1e300); }); E(function () { return 'a'.padStart(536870889); }); E(function () { return 'a'.padEnd(Infinity, 'xy'); }); E(function () { return 'a'.includes({[Symbol.match]: true}); }); E(function () { return 'a'.startsWith({[Symbol.match]: true}); }); E(function () { return 'a'.endsWith({[Symbol.match]: true}); }); E(function () { return 'a'.replaceAll({[Symbol.match]: true, flags: ''}, ''); }); E(function () { return 'a'.matchAll({[Symbol.match]: true, flags: ''}); }); E(function () { return 'a'.replaceAll({[Symbol.match]: true}, ''); }); E(function () { return 'a'.matchAll({[Symbol.match]: true, flags: null}); });"#,
    r#"var bad = [-1, 1.5, 0x110000, NaN, Infinity, undefined, 'x', '-1', {}, [1, 2], -0.5, 1e21]; for (var i = 0; i < bad.length; i++) E(function () { return String.fromCodePoint(bad[i]); }); E(function () { return String.raw(); }); E(function () { return String.raw(null); }); E(function () { return String.raw({}); }); E(function () { return String.raw({raw: null}); }); E(function () { return 'a'.concat(Symbol()); }); E(function () { return 'a'.at(Symbol()); }); E(function () { return new String(Symbol()); }); E(function () { return 'a'.slice({valueOf: function () { return {}; }, toString: function () { return {}; }}); }); E(function () { return String(Object.create(null)); });"#,
    // Where the text names a value.
    r#"E(function () { return 'a'.repeat([-1]); }); E(function () { return 'a'.repeat({valueOf: function () { return -1; }}); }); E(function () { return 'a'.repeat(' -1 '); }); E(function () { return 'a'.repeat(-1e21); }); var vs = [5, -0, 1.5, 'f', '', true, {}, [], Symbol('d')], ks = ['replace', 'split', 'matchAll'], qs = [5, 1.5, 'f', '', false, {}, [1]], ls = ['match', 'search']; for (var i = 0; i < 9; i++) for (var j = 0; j < 3; j++) { var o = {flags: 'g'}; o[Symbol[ks[j]]] = vs[i]; E(function () { return 'a'[ks[j]](o, 1); }); } for (i = 0; i < 7; i++) for (j = 0; j < 2; j++) { o = {}; o[Symbol[ls[j]]] = qs[i]; E(function () { return 'a'[ls[j]](o); }); } E(function () { return 'a'.replaceAll({[Symbol.replace]: 5}, 1); });"#,
    // One of the two texts has at most 100 units of a string.
    r#"var ns = [100, 101, 3000]; for (var i = 0; i < 3; i++) { var v = 'y'.repeat(ns[i]), s = {[Symbol.split]: v}, r = {[Symbol.replace]: v}; E(function () { return 'x'.split(s); }); E(function () { return 'x'.replace(r, ''); }); E(function () { return 'x'.replaceAll(r, ''); }); } E(function () { return 'x'.split({[Symbol.split]: 'é日'.repeat(60)}); });"#,
    r#"var p = String.prototype, names = ['anchor', 'big', 'blink', 'bold', 'fontcolor', 'fontsize', 'fixed', 'isWellFormed', 'italics', 'link', 'localeCompare', 'normalize', 'small', 'strike', 'sub', 'sup', 'toWellFormed', 'toLocaleLowerCase', 'toLocaleUpperCase', 'toLowerCase', 'toUpperCase']; for (var i = 0; i < names.length; i++) { E(function () { return p[names[i]].call(null); }); E(function () { return p[names[i]].call(undefined, 'x'); }); }"#,
    r#"var next = 'a'[Symbol.iterator]().next, rs = [undefined, null, 5, 'x', true, {}, []]; for (i = 0; i < 7; i++) E(function () { return next.call(rs[i]); }); E(function () { return String.prototype[Symbol.iterator].call(null); }); E(function () { return 'a'.normalize('nfc'); }); E(function () { return 'a'.normalize(null); });"#,
];

/// Long texts: what is too long, and work that must not grow with the square of the length. Nothing here is itself
/// long enough to matter to the heap.
const STRING_LARGE: &[&str] = &[
    r#"var K = 'k'.repeat(1024), M = K.repeat(1024); print(M.length, T(function () { return M.repeat(512); }), T(function () { return M.repeat(513); }), T(function () { return 'ab'.repeat(268435445); }), T(function () { return 'é'.repeat(536870889); }), T(function () { return '日'.repeat(536870889); }), T(function () { return M.padStart(536870889, 'x'); }), T(function () { return M.padEnd(4294967297, 'x'); }), T(function () { return M.padEnd(4294967297, '').length; }), T(function () { return M.replaceAll('k', K); }), T(function () { return M.replaceAll('', K); }), T(function () { return K.replaceAll('k', M); }), T(function () { return K.replaceAll('k', '$`$&' + M); }), T(function () { var a = []; for (var i = 0; i < 600; i++) a.push(M); return ''.concat.apply('', a); }));"#,
    r#"var big = 'ab'.repeat(5000); print(big.length, big.indexOf('ba', 9000), big.lastIndexOf('ab'), big.slice(-3), big.split('b').length, big.split('').length, big.replaceAll('a', '').length, big.replaceAll('', '-').length, big.trimEnd().charAt(9999), big.padEnd(10005, 'xyz').slice(-5), big.concat(big).length, big.trim().length, big.substring(9998), big.at(-1), big.endsWith('abab'), big.includes('aa'), (big + '日').indexOf('日'), big.replace('ba', '$`').length);"#,
    // A needle that nearly matches everywhere.
    r#"var a = 'a'.repeat(200000), half = 'a'.repeat(100000); print(a.indexOf(half + 'b'), a.indexOf('b' + half), a.lastIndexOf(half + 'b'), a.lastIndexOf('b' + half), a.includes(half + 'b' + half), a.split(half + 'b').length, a.replaceAll('b' + half, '').length, (a + '日').indexOf(half + 'b'), (a + '日').indexOf(half + '日'), ('ab'.repeat(50000)).indexOf('ab'.repeat(25000) + 'b'), a.indexOf(half, 100000), a.lastIndexOf(half, 0));"#,
    // One character or a short piece at a time, from a long text and into one.
    r#"var s = 'abcdefghij'.repeat(3000), n = 0; for (var i = 0; i < s.length; i++) n = (n * 31 + s.charCodeAt(i)) % 65521; print(n); n = 0; for (i = 0; i < s.length; i += 7) n = (n + s.charAt(i).length + s.slice(i, i + 3).length + s.substring(i, i + 9).length + (s.startsWith('abc', i) ? 1 : 0) + s.at(-i - 1).length) % 65521; print(n); var p = 0; n = 0; while ((p = s.indexOf('j', p)) !== -1) { n++; p++; } print(n); var out = ''; for (i = 0; i < 6000; i++) out += s[i]; print(out.length, out === s.slice(0, 6000)); var rest = s.slice(0, 3000), steps = 0; while (rest.length) { rest = rest.slice(3); steps++; } print(steps);"#,
    r#"var sp = ' '.repeat(50000); print((sp + 'x' + sp).trim().length, (sp + 'x' + sp).trimStart().length, (sp + 'x' + sp).trimEnd().length, sp.trim().length, ('x' + sp + 'x').trim().length); var d = '\ud83d\ude00'.repeat(20000); print(d.codePointAt(39998), d.split('\ude00').length); var many = []; for (var i = 0; i < 3000; i++) many.push('part' + i); print(''.concat.apply('', many).length, many.join('').length);"#,
    // What is too long is so before the next argument is looked at.
    r#"var M = 'k'.repeat(1048576), ms = []; for (var i = 0; i < 510; i++) ms.push(M); print(M.concat.apply(M, ['a', L('x', 'b')]).length, log.join(' ')); log = []; ms.push(L('y', M), L('z', ''), {toString: function () { throw new TypeError('mine'); }}); E(function () { return M.concat.apply(M, ms); }); print(log.join(' '));"#,
    r#"var d = '\ud83d\ude00'.repeat(20000), big = 'ab'.repeat(5000); print(d.isWellFormed(), (d + '\ud83d').isWellFormed(), (d + '\ud83d').toWellFormed().charCodeAt(40000), d.toWellFormed() === d, big.toUpperCase().charAt(9999), big.toUpperCase().toLowerCase() === big);"#,
];

/// The functions that put a string in a tag.
const STRING_HTML: &[&str] = &[
    r#"var fs = ['anchor', 'big', 'blink', 'bold', 'fixed', 'fontcolor', 'fontsize', 'italics', 'link', 'small', 'strike', 'sub', 'sup'], vs = ['v', '"', 'a"b"c', "'<&>", '&quot;', undefined, null, 5, '', 'é日', '\ud83d', [1, 2]]; for (var i = 0; i < fs.length; i++) { var f = String.prototype[fs[i]]; S('text'[fs[i]](), ''[fs[i]]('x'), '<"&'[fs[i]]('x', 'y'), f.call(12, 1)); if (f.length) for (var j = 0; j < vs.length; j++) S('t'[fs[i]](vs[j])); print(f.length, T(function () { return f.call(null); }), T(function () { return 'a'[fs[i]](Symbol()); }), T(function () { return f.call(Symbol()); })); }"#,
];

/// Changing case, which is the same everywhere but for a locale's own rules.
const STRING_CASE: &[&str] = &[
    r#"S('Hello World 123'.toLowerCase(), 'Hello World 123'.toUpperCase(), ''.toUpperCase(), ''.toLowerCase(), 'àéîõüÿ'.toUpperCase(), 'ÀÉÎÕÜŸ'.toLowerCase(), 'ß'.toUpperCase(), 'straße'.toUpperCase(), 'ẞ'.toLowerCase(), 'µ'.toUpperCase(), '×÷'.toUpperCase(), '×÷'.toLowerCase(), 'ı'.toUpperCase(), 'İ'.toLowerCase(), 'Iİ'.toLowerCase(), 'i'.toUpperCase(), 'ŉ'.toUpperCase(), 'ǰ'.toUpperCase(), 'ΐ'.toUpperCase(), 'ﬁﬂﬀﬃﬄﬅﬆ'.toUpperCase(), 'ǆǅǄ'.toUpperCase(), 'ǆǅǄ'.toLowerCase(), 'K'.toLowerCase(), 'Å'.toLowerCase(), 'Ω'.toLowerCase(), 'ᾳ'.toUpperCase(), 'ᾼ'.toLowerCase(), 'ᾼ'.toUpperCase(), 'ᾷ'.toUpperCase(), 'ა'.toUpperCase(), 'Ა'.toLowerCase(), 'Ⴀ'.toLowerCase(), 'ꭰ'.toUpperCase(), 'Ꭰ'.toLowerCase(), 'ᏸ'.toUpperCase());"#,
    r#"S('\ud801\udc00'.toLowerCase(), '\ud801\udc28'.toUpperCase(), '\ud801'.toLowerCase(), '\udc00\ud801'.toLowerCase(), 'a\ud800b'.toUpperCase(), 'A\udc00B'.toLowerCase(), '\ud83d\ude00a'.toUpperCase(), '\ud83aé'.toUpperCase(), '\ud83a\udd22'.toUpperCase(), '\ud83a\udd00'.toLowerCase(), 'ab\ud83d'.toUpperCase(), 'ß\ud800ß'.toUpperCase());"#,
    // A capital sigma at the end of a word, and what is a word.
    r#"var w = ['Σ', 'ΑΣ', 'ΣΑ', 'ΑΣΑ', 'ΑΣ ', ' Σ', 'ΑΣ Α', 'Α ΣΑ', 'ΑΣΣ', 'ΣΣ', 'ΟΔΥΣΣΕΎΣ ΟΔΟΣ', 'AΣ', 'aΣb', 'aΣ1', '1Σ', "ΑΣ'", "ΑΣ'Α", 'ΑΣ.Α', 'ΑΣ.', 'Α.Σ', 'Α:Σ', '.Σ', 'ΑΣ-Α', 'Α\u0301Σ', 'ΑΣ\u0301', 'ΑΣ\u0301Α', '\u0301Σ', 'Α\u00adΣ', 'ΑΣ\u00adΑ', 'Α\u200dΣ', '日Σ', 'ΑΣ日', 'ʰΣ', 'ΑʰΣ', 'ªΣ', 'ΑΣª', 'Σς', 'ςΣ', 'Α\ud800Σ', 'ΑΣ\ud800', 'ΑΣ\ud800Α', '\ud801\udc00Σ', 'ΑΣ\ud801\udc00', 'Α\ud83d\ude00Σ', '\ud834\udd67Σ', 'Α\ud834\udd67Σ', 'ΑΣ\ud834\udd67Α', 'ǅΣ', 'ⅠΣ', 'ⓐΣ', 'ΑΣⓐ', 'ʔΣ', 'ʕΣ', 'ΑΣʕ', 'ΑΣʔ']; for (var i = 0; i < w.length; i++) S(w[i], w[i].toLowerCase());"#,
    r#"var a = 'a'.repeat(3000), m = a + 'Σ' + '\u0301'.repeat(500); S(m.toLowerCase().charCodeAt(3000), (m + 'a').toLowerCase().charCodeAt(3000), ('\u0301'.repeat(300) + 'Σ').toLowerCase().charCodeAt(300), ('Σ'.repeat(200)).toLowerCase().charCodeAt(199), ('Σ'.repeat(200)).toLowerCase().charCodeAt(198), ('a' + '.Σ'.repeat(100)).toLowerCase().charCodeAt(200), ('a' + '.Σ'.repeat(100)).toLowerCase().charCodeAt(198));"#,
    r#"var a = 'abcdefghijklmnopqrstuvwxyz', A = a.toUpperCase(); print(A, A.toLowerCase() === a); var r = []; for (var n = 0; n < 40; n++) { var s = (a + a).slice(0, n); r.push((s + 'É').toLowerCase().length, (s.toUpperCase() + 'é').toUpperCase().slice(-2), (s + 'ß').toUpperCase().length, (s + 'ÿ').toUpperCase().charCodeAt(n), (s + '日').toUpperCase().slice(-2)); } print(r.join(' ')); S('@[`{'.toLowerCase(), '@[`{'.toUpperCase(), 'AZ'.toLowerCase(), 'az'.toUpperCase(), '\u0000\u007f\u0080'.toUpperCase(), new String('Ab').toUpperCase(), String.prototype.toLowerCase.call(['A', 'B']));"#,
    // Every code point, in runs: what the lengths and the units of the results add up to.
    r#"var from = [0, 0x100, 0x200, 0x300, 0x400, 0x500, 0x1000, 0x1300, 0x1c00, 0x1d00, 0x1e00, 0x1f00, 0x2000, 0x2100, 0x2400, 0x2c00, 0x2d00, 0xa600, 0xa700, 0xab00, 0xfb00, 0xff00, 0x10400, 0x10500, 0x10c00, 0x10d00, 0x11800, 0x16e00, 0x1e900]; for (var i = 0; i < from.length; i++) { var a = []; for (var c = from[i]; c < from[i] + 256; c++) a.push(c); var s = String.fromCodePoint.apply(null, a), u = s.toUpperCase(), l = s.toLowerCase(), x = 0, y = 0; for (var k = 0; k < u.length; k++) x = (x * 31 + u.charCodeAt(k)) % 1000000007; for (k = 0; k < l.length; k++) y = (y * 31 + l.charCodeAt(k)) % 1000000007; print(from[i], u.length, x, l.length, y); }"#,
    // The letters of Unicode 17.
    r#"var c = [0xa7ce, 0xa7d2, 0xa7d4]; for (var i = 0; i < 3; i++) S(String.fromCharCode(c[i]).toLowerCase(), String.fromCharCode(c[i] + 1).toUpperCase(), String.fromCharCode(c[i]).toUpperCase(), String.fromCharCode(c[i] + 1).toLowerCase(), ('a' + String.fromCharCode(c[i])).toLowerCase()); for (c = 0x16ea0; c < 0x16eba; c++) S(c, String.fromCodePoint(c).toLowerCase(), String.fromCodePoint(c + 27).toUpperCase(), String.fromCodePoint(c + 27).toLowerCase()); function sigma(c) { var x = String.fromCodePoint(c); return +(('aΣ' + x).toLowerCase().charCodeAt(1) === 0x3c3) + '' + +(('aΣ' + x + 'a').toLowerCase().charCodeAt(1) === 0x3c3) + +((x + 'Σ').toLowerCase().slice(-1) === 'ς') + +(('a' + x + 'Σ').toLowerCase().slice(-1) === 'ς'); } var t = [0x295, 0x294, 0x296, 0x1ace, 0x1acf, 0x1add, 0x1ade, 0x1adf, 0x1ae0, 0x1aeb, 0x1aec, 0xa7ce, 0xa7cf, 0xa7d0, 0xa7d2, 0xa7d3, 0xa7d4, 0xa7d5, 0xa7f0, 0xa7f1, 0xa7f2, 0x10ec4, 0x10ec5, 0x10ec6, 0x10ef9, 0x10efa, 0x10efb, 0x10efc, 0x11b5f, 0x11b60, 0x11b61, 0x11b62, 0x11b64, 0x11b65, 0x11b66, 0x11b67, 0x11dd8, 0x11dd9, 0x11dda, 0x16e9f, 0x16ea0, 0x16eb8, 0x16eb9, 0x16eba, 0x16ebb, 0x16ed3, 0x16ed4, 0x16ff1, 0x16ff2, 0x16ff3, 0x16ff4, 0x1e6e2, 0x1e6e3, 0x1e6e4, 0x1e6e5, 0x1e6e6, 0x1e6e7, 0x1e6ed, 0x1e6ee, 0x1e6ef, 0x1e6f0, 0x1e6f4, 0x1e6f5, 0x1e6f6, 0x1e6fe, 0x1e6ff, 0x1e700], r = []; for (i = 0; i < t.length; i++) r.push(sigma(t[i])); print(r.join(' '));"#,
    r#"var one = 'ab\u00e9\u00ff', cut = (one + '\u0100').slice(0, 4); print(cut.toUpperCase() === one.toUpperCase(), cut.toLowerCase() === one, cut.toUpperCase().length);"#,
];

/// Iteration by characters, and what goes through it.
const STRING_ITERATION: &[&str] = &[
    r#"var p = String.prototype, d = Object.getOwnPropertyDescriptor(p, Symbol.iterator); print(d.value.name, d.value.length, d.writable, d.enumerable, d.configurable, 'prototype' in d.value); var it = 'a'[Symbol.iterator](), P = Object.getPrototypeOf(it); print(Object.getOwnPropertyNames(it).length, Object.getOwnPropertyNames(P).join(' '), P[Symbol.toStringTag], Object.prototype.toString.call(it), P.next.length, P.next.name, Object.getOwnPropertySymbols(P).length, it[Symbol.iterator]() === it, Object.getPrototypeOf(P) === Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]()))); d = Object.getOwnPropertyDescriptor(P, Symbol.toStringTag); print(d.writable, d.enumerable, d.configurable); d = Object.getOwnPropertyDescriptor(P, 'next'); print(d.writable, d.enumerable, d.configurable);"#,
    r#"var it = 'a\ud83d\ude00\ud83d'[Symbol.iterator](), r; for (var i = 0; i < 6; i++) { r = it.next(); S(r.value, r.done, Object.getOwnPropertyNames(r).join()); } var P = Object.getPrototypeOf(it); print(T(function () { return P.next.call({}); }), T(function () { return P.next.call('a'); }), T(function () { return String.prototype[Symbol.iterator].call(null); }), T(function () { return String.prototype[Symbol.iterator].call(Symbol()); }), String.prototype[Symbol.iterator].call(12).next().value, T(function () { return String.prototype[Symbol.iterator].call({toString: function () { throw 'now'; }}); }));"#,
    r#"for (var c of 'a\ud83d\ude00\ude00é日') S(c); S([...'h\ud83d\ude00i'], [...''], [...new String('xy')], Math.max(...'1392')); for (var k of new String('pq')) S(k); var s = 'abc'; for (var ch of s) { s = 'changed'; S(ch); }"#,
    r#"String.prototype[Symbol.iterator] = function () { var n = 0, t = this; return {next: function () { return {value: t.length + n, done: n++ > 1}; }}; }; S([...'abc']); var out = []; for (var x of 'zz') out.push(x); print(out.join());"#,
    r#"E(function () { return Object.fromEntries('ab'); }); E(function () { return Object.fromEntries('\ud83d\ude00'); }); print(Object.getOwnPropertyNames(Object.fromEntries('')).length);"#,
];

/// What depends on a locale or on Unicode's data, where neither can change the answer.
const STRING_LOCALE: &[&str] = &[
    r#"var d = ['2026-12-24', '2025-01-31', '2026-02-01', '2026-02-01', '1999-12-31', '2026-11-30']; print(d.slice().sort(function (a, b) { return a.localeCompare(b); }).join(' ')); print(d.slice().sort(function (a, b) { return b.localeCompare(a); }).join(' ')); var ps = [['a', 'a'], ['', ''], ['1', '2'], ['2', '1'], ['12:30', '12:29'], ['2026-12-24T10:00:00.000Z', '2026-12-24T09:59:59.999Z'], ['24/12/2026', '25/12/2025'], ['1 000', '2 000'], ['日é', '日é'], ['#1', '#2'], ['00', '01']], r = []; for (var i = 0; i < ps.length; i++) r.push(ps[i][0].localeCompare(ps[i][1])); print(r.join(' '), 'undefined'.localeCompare(), '5'.localeCompare(5), '4'.localeCompare(5), 'a'.localeCompare('a', undefined, undefined), Object.is('a'.localeCompare('a'), 0)); String.prototype.localeCompare.call(L('this', '1'), L('that', '2')); print(log.join(' '), T(function () { return 'a'.localeCompare(Symbol()); }));"#,
    r#"S('Hello World'.toLocaleLowerCase(), 'HELLO WORLD'.toLocaleUpperCase(), 'abc'.toLocaleUpperCase(undefined), 'abC'.toLocaleLowerCase(), ''.toLocaleLowerCase(), 'xyz-1'.toLocaleUpperCase(), String.prototype.toLocaleLowerCase.call(12), String.prototype.toLocaleUpperCase.call(['a', 'b']));"#,
    r#"var one = String.fromCharCode.apply(null, Array.apply(null, {length: 256}).map(function (x, i) { return i; })); print(one.length, one.normalize() === one, one.normalize('NFC') === one, one.slice(0, 192).normalize('NFD') === one.slice(0, 192), one.slice(0, 160).normalize('NFKC') === one.slice(0, 160), one.slice(0, 160).normalize('NFKD') === one.slice(0, 160)); S('abc'.normalize(), ''.normalize(), 'é'.normalize(undefined), ''.normalize('NFKD'), 'a'.normalize(['NFD'])); var fs = ['nfc', '', null, 'NFX', 'NFC ', 1, Symbol()], r = []; for (var i = 0; i < fs.length; i++) r.push(T(function () { return 'a'.normalize(fs[i]); }), T(function () { return 'e\u0301'.normalize(fs[i]); })); print(r.join(' ')); String.prototype.normalize.call(L('this', 'a'), L('form', 'NFC')); print(log.join(' '));"#,
];

/// What needs a locale's rules or Unicode's data.
const MUST_STOP: &[&str] = &[
    r#"print('a'.localeCompare('b'));"#,
    r#"print('2026-12-24'.localeCompare('2026-1-1'));"#,
    r#"print('1a'.localeCompare('2a'));"#,
    r#"print('1'.localeCompare('2', 'ko'));"#,
    r#"print('a'.localeCompare('\ud800', 'en'));"#,
    r#"print('\u00e4'.repeat(1100000).localeCompare('b', 'en'));"#,
    r#"print('10'.localeCompare('9', undefined, {numeric: true}));"#,
    r#"print('I'.toLocaleLowerCase());"#,
    r#"print('i'.toLocaleUpperCase());"#,
    r#"print('\u00c9'.toLocaleLowerCase());"#,
];

#[test]
fn normalize_and_locale_case_work() {
    let cases = [
        (
            "print('e\\u0301'.normalize('NFC') === '\\u00e9', '\\u00e9'.normalize('NFD') === 'e\\u0301', '\\u00bd'.normalize('NFKC'), '\\u00a0'.normalize('NFKD') === ' ');",
            "true true 1\u{2044}2 true\n# ok\n",
        ),
        (
            "print('I'.toLocaleLowerCase('tr') === '\\u0131', 'i'.toLocaleUpperCase('tr') === '\\u0130', 'I\\u0307'.toLocaleLowerCase('tr') === 'i', 'abc'.toLocaleUpperCase('en'), 'I\\u0300'.toLocaleLowerCase('lt') === 'i\\u0307\\u0300', 'άέήίόύώ'.toLocaleUpperCase('el'));",
            "true true true ABC true ΑΕΗΙΟΥΩ\n# ok\n",
        ),
        (
            "var c = new Intl.Collator('en', {usage: 'search', collation: 'phonebk'}); print(c.resolvedOptions().usage, c.resolvedOptions().collation, c.compare('a', 'b'));",
            "search default -1\n# ok\n",
        ),
    ];
    on_script_thread(move || {
        for (source, expected) in cases {
            for stress in [0, 1] {
                assert_eq!(
                    SgEngine::with_stress(stress).try_run(source).map(|o| o.render()).as_deref(),
                    Ok(expected),
                    "{source}"
                );
            }
        }
    });
}

/// The order of texts in English: every pair of the ASCII characters that count, words, and what a locale may be.
const STRING_ENGLISH: &[&str] = &[
    r#"var c = []; for (var i = 0; i < 128; i++) if (i > 31 && i < 127 || i > 8 && i < 14) c.push(String.fromCharCode(i)); for (var a of c) print(a.charCodeAt(0), c.map((b) => '<=>'[a.localeCompare(b, 'en') + 1]).join(''));"#,
    r#"var c = []; for (var i = 0; i < 128; i++) if (i > 31 && i < 127 || i > 8 && i < 14) c.push(String.fromCharCode(i)); for (var a of c) print(a.charCodeAt(0), c.map((b) => '<=>'[('x' + a + 'y').localeCompare('x' + b + 'Y', 'en-US') + 1]).join(''));"#,
    r#"var c = []; for (var i = 0; i < 128; i++) if (i > 31 && i < 127 || i > 8 && i < 14) c.push(String.fromCharCode(i)); var seed = 9; function rnd(n) { seed = (Math.imul(seed, 1103515245) + 12345) >>> 0; return (seed >>> 8) % n; } function word(set) { var s = '', n = 1 + rnd(9); while (n--) s += set[rnd(set.length)]; return s; } for (var set of [c, [...'aAbB'], [...'eEtT oO019-']]) { var w = []; for (var i = 0; i < 1000; i++) w.push(word(set)); w.sort((a, b) => a.localeCompare(b, 'en')); print(JSON.stringify(w)); }"#,
    r#"var w = 'resume Resume RESUME re-sume re sume resumes coop co-op co_op CO-OP Coop item1 item10 item2 Item2 item 2 a.b a-b a/b a@b.c A@B.C #tag $5 5 50 5a don\'t dont do Do DO'.split(' '); w.push('', ' ', 'co op', 'new york', 'New York', 'newark'); print(w.slice().sort((a, b) => a.localeCompare(b, 'en')).join('|')); print(w.sort((a, b) => b.localeCompare(a, 'en-US')).join('|')); print('a'.localeCompare('b', 'en', undefined), Object.is('a'.localeCompare('a', 'en'), 0), 'é日'.localeCompare('é日', 'en'), 'nul'.localeCompare(null, 'en'), 'undefined'.localeCompare(undefined, 'en'));"#,
    r#"var long = 'ab '.repeat(5000); print((long + 'x').localeCompare(long + 'X', 'en'), long.localeCompare(long + ' ', 'en'), (long + 'Z').localeCompare(long + 'a', 'en'), ''.localeCompare(long, 'en'));"#,
];

/// Texts that need the whole collation: accents, scripts, symbols, forms of one character, what counts for nothing.
const STRING_COLLATE: &[&str] = &[
    r#"var w = 'Zebra zebra Äpfel äpfel apfel Apfel Émile emile été etE éte ete naïve naive coöperate cooperate co-operate œuvre oeuvre ǆ dž ß ss SS ẞ ñandú nandu ø o Ø å a å Å ﬁ fi ½ 1 ² 2 ₂ １ 三 二 一 东 京 あ ア ぁ ｱ か が ガ 가 각 힣 א ש ا ب я Я ё е Ω ω Ω 😀 😁 🇩🇪 🇫🇷 € $ £ – — - ‐ … ... “ " ‘ \' « ©'.split(' '); w.push('\u00a0', ' ', '\u200b', '', 'a\u0301', 'á', 'a\0'); print(w.slice().sort((a, b) => a.localeCompare(b, 'en') || (a < b ? -1 : a > b ? 1 : 0)).map((x) => JSON.stringify(x)).join(' ')); print(w.slice(1).map((x, i) => x.localeCompare(w[i], 'en-US')).join(' '));"#,
    r#"print('a\u0301'.localeCompare('\u00e1', 'en'), 'q\u0307\u0323'.localeCompare('q\u0323\u0307', 'en'), '\u1100\u1161'.localeCompare('\uac00', 'en'), 'a\0b'.localeCompare('ab', 'en'), 'a\u00adb'.localeCompare('ab', 'en'), Object.is('\u212b'.localeCompare('\u00c5', 'en'), 0)); print(['a', 'ä', 'z'].includes('ä'), 'réservé'.localeCompare('RESERVE', 'en'), 'réservé'.localeCompare('reserve', 'en'), 'cote'.localeCompare('coté', 'en'), 'coté'.localeCompare('côte', 'en')); print(('é' + 'x'.repeat(100000)).localeCompare('é' + 'x'.repeat(100000) + 'y', 'en'));"#,
];

/// The same without naming a locale, for a host that has one.
const STRING_HERE: &[&str] = &[
    r#"var c = []; for (var i = 0; i < 128; i++) if (i > 31 && i < 127 || i > 8 && i < 14) c.push(String.fromCharCode(i)); for (var a of c) print(a.charCodeAt(0), c.map((b) => '<=>'[a.localeCompare(b) + 1]).join(''));"#,
    r#"var c = []; for (var i = 0; i < 128; i++) if (i > 31 && i < 127 || i > 8 && i < 14) c.push(String.fromCharCode(i)); var seed = 9; function rnd(n) { seed = (Math.imul(seed, 1103515245) + 12345) >>> 0; return (seed >>> 8) % n; } function word(set) { var s = '', n = 1 + rnd(9); while (n--) s += set[rnd(set.length)]; return s; } for (var set of [c, [...'aAbB'], [...'eEtT oO019-']]) { var w = []; for (var i = 0; i < 1000; i++) w.push(word(set)); w.sort((a, b) => a.localeCompare(b)); print(JSON.stringify(w)); }"#,
    r#"var w = 'resume Resume RESUME re-sume re sume resumes coop co-op co_op CO-OP Coop item1 item10 item2 Item2 item 2 a.b a-b a/b a@b.c A@B.C #tag $5 5 50 5a don\'t dont do Do DO'.split(' '); w.push('', ' ', 'co op', 'new york', 'New York', 'newark'); print(w.slice().sort((a, b) => a.localeCompare(b)).join('|')); print(w.sort((a, b) => b.localeCompare(a)).join('|')); print('a'.localeCompare('b', 'en', undefined), Object.is('a'.localeCompare('a'), 0), 'é日'.localeCompare('é日'), 'nul'.localeCompare(null), 'undefined'.localeCompare(undefined));"#,
];

/// A list's programs with `HELP` before each.
fn with_help(programs: &[&str]) -> Vec<String> {
    programs.iter().map(|p| format!("{HELP}{p}")).collect()
}

#[test]
fn texts_are_in_the_order_of_chromes_english() {
    as_chrome_unmoved("STRING_ENGLISH", with_help(STRING_ENGLISH));
}

#[test]
fn other_texts_are_in_the_order_of_chromes_english_too() {
    as_chrome("STRING_COLLATE", with_help(STRING_COLLATE));
}

/// Knows its locale and nothing else.
pub(crate) struct English;

impl Host for English {
    fn now(&self) -> f64 {
        0.0
    }

    fn zone(&self, _: i64, _: Side) -> Option<Zone> {
        None
    }

    fn locale(&self) -> Option<&str> {
        Some("en-US")
    }
}

#[test]
fn a_program_that_names_no_locale_gets_the_hosts() {
    as_chrome_prepared("STRING_HERE", with_help(STRING_HERE), InEnglish);
}

/// With [`English`] for the host.
#[derive(Clone)]
pub(super) struct InEnglish;

impl Prepared for InEnglish {
    fn prepare<S: Store>(&self, engine: &mut SgEngine<S>) {
        engine.set_host(Box::new(English));
    }
}

#[test]
fn string_itself_and_its_objects_answer_as_in_chrome() {
    as_chrome("STRING_OBJECT", with_help(STRING_OBJECT));
}

#[test]
fn reading_and_cutting_answer_as_in_chrome() {
    as_chrome("STRING_READ", with_help(STRING_READ));
}

#[test]
fn searching_answers_as_in_chrome() {
    as_chrome("STRING_SEARCH", with_help(STRING_SEARCH));
}

#[test]
fn generated_searches_answer_as_in_chrome() {
    as_chrome_unmoved("STRING_GENERATED", with_help(STRING_GENERATED));
}

#[test]
fn split_and_replace_answer_as_in_chrome() {
    as_chrome("STRING_SPLIT_AND_REPLACE", with_help(STRING_SPLIT_AND_REPLACE));
}

#[test]
fn the_order_of_conversions_is_as_in_chrome() {
    as_chrome("STRING_ORDER", with_help(STRING_ORDER));
}

#[test]
fn the_errors_say_what_they_do_in_chrome() {
    as_chrome("STRING_ERRORS", with_help(STRING_ERRORS));
}

#[test]
fn long_strings_answer_as_in_chrome() {
    as_chrome_unmoved("STRING_LARGE", with_help(STRING_LARGE));
}

#[test]
fn the_html_functions_answer_as_in_chrome() {
    as_chrome("STRING_HTML", with_help(STRING_HTML));
}

#[test]
fn changing_case_answers_as_in_chrome() {
    as_chrome("STRING_CASE", with_help(STRING_CASE));
}

#[test]
fn iteration_answers_as_in_chrome() {
    as_chrome("STRING_ITERATION", with_help(STRING_ITERATION));
}

#[test]
fn what_no_locale_changes_answers_as_in_chrome() {
    as_chrome("STRING_LOCALE", with_help(STRING_LOCALE));
}

#[test]
fn what_string_lacks_stops_the_program() {
    must_stop(MUST_STOP);
}

/// Work on a long text is work: one call that does much of it comes to the interrupt word by itself.
#[test]
fn one_call_on_a_long_string_stops_at_the_interrupt_word() {
    use sg_vm::{model::Model, Halt, Vm};
    use std::sync::{atomic::AtomicU64, Arc};
    for (work, long) in [
        ("s.length", false),
        ("s.indexOf(s)", true),
        ("s.lastIndexOf(s)", true),
        ("s.indexOf('b')", true),
        ("s.lastIndexOf('b')", true),
        ("s.endsWith(s)", true),
        ("s.split('b')", true),
        ("s.replaceAll('b', 'c')", true),
        ("s.repeat(2)", true),
    ] {
        let mut vm = Vm::new(Model::new(1 << 17, 0)).unwrap();
        assert!(sg_builtins::install(&vm).is_ok());
        let load = |vm: &Vm<Model>, source: &str| vm.load(&sg_bytecode::compile(source, 1 << 20).expect("compiles")).expect("verifies");
        let make = load(&vm, "var s = 'a'.repeat(400000);");
        assert!(vm.run(make).is_ok(), "nothing interrupts this one");
        vm.set_interrupt(Arc::new(AtomicU64::new(7)), 7);
        let program = load(&vm, work);
        assert_eq!(matches!(vm.run(program), Err(Halt::Interrupted)), long, "{work}");
    }
}

/// `+` with a text: what an empty side leaves out is the copy, not the other side's conversion or its errors.
const STRING_ADDED: &[&str] = &[
    r#"var v = ['', 'a', 0, -0, 1.5, NaN, 1e21, true, null, undefined, [], [1, 2], {}, new String(''), new String('ab'), new Number(7), Object(Symbol.iterator)]; function t(f) { try { var r = f(); return typeof r + ':' + r; } catch (e) { return e.name + ': ' + e.message; } } for (var i = 0; i < v.length; i++) print(t(function () { return '' + v[i]; }), '|', t(function () { return v[i] + ''; }), '|', t(function () { return 'x' + v[i]; }), '|', t(function () { return v[i] + 'x'; }), '|', t(function () { return new String('') + v[i]; }), '|', t(function () { return v[i] + new String(''); }));"#,
    r#"var log = []; function V(n, v, s) { return {valueOf: function () { log.push(n + '.v'); return v; }, toString: function () { log.push(n + '.s'); return s; }}; } function t(f) { log = []; var r; try { r = f(); r = typeof r + ':' + r; } catch (e) { r = e.name + ': ' + e.message; } print(r, log.join(' ')); } t(function () { return V('a', '', 'A') + V('b', 1, 'B'); }); t(function () { return V('a', 1, 'A') + V('b', '', 'B'); }); t(function () { return V('a', {}, '') + V('b', {}, 'B'); }); t(function () { return '' + V('b', {}, {}); }); t(function () { return V('a', '', 'A') + Symbol(); }); t(function () { return Symbol() + V('b', '', 'B'); }); t(function () { return '' + Symbol(); }); t(function () { return Symbol() + ''; }); t(function () { return V('a', Symbol(), 'A') + V('b', '', 'B'); }); t(function () { return V('a', '', 'A') + {valueOf: function () { log.push('stop'); throw new RangeError('mine'); }}; }); t(function () { return {valueOf: function () { log.push('stop'); throw new RangeError('mine'); }} + V('b', '', 'B'); }); var h = {}; h[Symbol.toPrimitive] = function (hint) { log.push(hint); return ''; }; t(function () { return h + 5; }); t(function () { return 5 + h; }); t(function () { return h + h; });"#,
    r#"var o = new String('ab'), r = '' + o; print(typeof r, r === 'ab', r === o, r == o, r.length); o.valueOf = function () { return ''; }; print(typeof (o + ''), (o + '').length, (o + 1)); o.toString = function () { return 'other'; }; print(o + '', String(o), `${o}`); var s = 'keep', u = s + ''; s += 'x'; print(s, u); var e = ''; for (var i = 0; i < 5; i++) e += ''; print(e === '', e.length); var w = '\ud83d' + ''; print(w.length, (w + '\ude00').length, w + '\ude00' === '\ud83d\ude00', '' + '\u4e2d');"#,
    r#"var a = 'start', old = [a]; for (var i = 0; i < 40; i++) { a += i % 3 ? '-' + i : ''; old.push(a); } print(a); print(old[1], old[7], old[20].length, old[40] === a); var b = old[10] + 'B', c = old[10] + 'C'; print(b.slice(-4), c.slice(-4), old[10] + 'B' === b, old[11].indexOf(old[10])); var d = a; d += d; d += d; print(d.length, d.lastIndexOf('start')); var p = ''; for (i = 0; i < 30; i++) p = i + p; print(p); print(1 + 2 + '' + 1 + 2, '' + 1 + 2, 1 + (2 + ''), 'a' + null + undefined + true);"#,
];

#[test]
fn adding_to_a_text_answers_as_in_chrome() {
    as_chrome("STRING_ADDED", with_help(STRING_ADDED));
}

/// An addition is counted even when it copies nothing: no loop runs here, so nothing else comes to the interrupt word.
#[test]
fn additions_that_copy_nothing_stop_at_the_interrupt_word() {
    use sg_vm::{model::Model, Halt, Vm, FUEL};
    use std::sync::{atomic::AtomicU64, Arc};
    let program = format!("var s = 'a', e = ''; {} s", "s = s + e; s = e + s;".repeat(FUEL as usize / 2 + 1));
    let run = |interrupted: bool| {
        let mut vm = Vm::new(Model::new(1 << 17, 0)).unwrap();
        assert!(sg_builtins::install(&vm).is_ok());
        if interrupted {
            vm.set_interrupt(Arc::new(AtomicU64::new(7)), 7);
        }
        let program = vm.load(&sg_bytecode::compile(&program, 1 << 20).expect("compiles")).expect("verifies");
        matches!(vm.run(program), Err(Halt::Interrupted))
    };
    assert!(!run(false));
    assert!(run(true));
}

// ---- lists of the library's part ----

/// How the errors of `String.prototype` name a value.
const STRING_NAMED: &[&str] = &[
    // `repeat` names what it cannot use.
    "var m = v => t(() => 'a'.repeat(v)); var T = Symbol.toStringTag, A = Array.prototype, was = A.toString; m(-1); m(Infinity); m(-Infinity); m('-2'); m([-1]); m({valueOf() { return -1; }}); var x = [-1]; x[T] = 'T'; m(x); A[T] = 'T'; m([-1]); delete A[T]; Object.prototype[T] = 'T'; m([-1]); m({valueOf() { return -1; }}); delete Object.prototype[T]; x = [-1]; x.toString = Object.prototype.toString; x.valueOf = () => -1; m(x); m('-1' + ' '.repeat(200)); m(Object(-3)); m(Object('-4')); m(Object.assign(new Error('e'), {valueOf() { return -1; }}));",
    "var T = Symbol.toStringTag, A = Array.prototype, was = A.toString, neg = v => { v.valueOf = () => -1; return v; }, m = v => t(() => 'a'.repeat(neg(v))); A.toString = Error.prototype.toString; m([1]); m(Object.assign([1], {name: 'N', message: 'm'})); A.toString = Symbol.prototype.toString; m([1]); A.toString = 5; m([1]); A.toString = was; var x = [1]; Object.setPrototypeOf(x, null); m(x); x = [1]; x.toString = function () { print('ran'); return 'mine'; }; m(x);",
    // What a method of another object must be, in both ways of saying so.
    r#"var m = v => { t(() => 'x'.split({[Symbol.split]: v})); t(() => 'x'.replace({[Symbol.replace]: v}, '')); t(() => 'x'.replaceAll({[Symbol.replace]: v, [Symbol.match]: false}, '')); }; m(5); m('s'); m(true); m(Symbol('y')); m({}); m([1]); m(new Error('e')); m(Object.create(null)); m('q'.repeat(99) + '\ud83d\ude00'); m('q'.repeat(101)); m(Symbol('q'.repeat(200))); var o = Object.assign([1], {[Symbol.replace]: 1}); t(() => 'x'.replaceAll(o, '')); o = new Error('E'); o[Symbol.replace] = Math; t(() => 'x'.replaceAll(o, ''));"#,
];

#[test]
fn strings_methods_name_a_value_as_chrome_does() {
    as_chrome("STRING_NAMED", showing(STRING_NAMED));
}
