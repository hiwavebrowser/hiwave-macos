//! `RegExp`: its lists, covering shape, construction, `exec`/`test`, legacy statics, literals, and the five
//! `Symbol.{match, matchAll, replace, search, split}` methods plus `String.prototype` dispatch. What a pattern matches
//! is the matcher's business (`crates/rustkit-js/tests/regex_chrome148.txt`); these lists ask for the objects around it.
use super::*;

/// `T` gives what a function returns or throws, `D` a property's descriptor, `M` everything a match has.
const HELP: &str = "function T(f) { try { var v = f(); return typeof v === 'string' ? JSON.stringify(v) : String(v); } catch (e) { return e.name + ': ' + e.message; } }
function D(o, n) { var d = Object.getOwnPropertyDescriptor(o, n); if (!d) return 'none'; return ['value' in d ? typeof d.value + (typeof d.value === 'function' ? ' ' + d.value.name + ' ' + d.value.length : '') : 'get ' + (d.get && d.get.name + d.get.length) + ' set ' + (d.set && d.set.name + d.set.length), +!!d.writable, +d.enumerable, +d.configurable].join(' '); }
function M(m) { return m && JSON.stringify([m.index, m.input, Array.prototype.slice.call(m), Reflect.ownKeys(m).join(), m.groups && Object.entries(m.groups), m.indices && [m.indices, Reflect.ownKeys(m.indices).join(), m.indices.groups && Object.entries(m.indices.groups)]], function (k, v) { return v === undefined ? 'undefined' : v; }); }
";

/// The objects: names, their order, `length`, `name`, attributes, and what a `this` of another kind gives.
const SHAPE: &[&str] = &[
    r"for (var n of Object.getOwnPropertyNames(RegExp)) print(n, D(RegExp, n)); print(D(RegExp, Symbol.species), D(globalThis, 'RegExp'), RegExp[Symbol.species] === RegExp, Object.getPrototypeOf(RegExp) === Function.prototype);",
    r"for (var n of Object.getOwnPropertyNames(RegExp.prototype)) print(n, D(RegExp.prototype, n)); print(Object.getPrototypeOf(RegExp.prototype) === Object.prototype, Object.prototype.toString.call(RegExp.prototype), Object.prototype.toString.call(/a/), typeof /a/, /a/ instanceof RegExp, RegExp.prototype.constructor === RegExp);",
    r"var r = /a/g; print(Reflect.ownKeys(r).join(), D(r, 'lastIndex'), r.lastIndex, Object.keys(r).length, JSON.stringify(r), delete RegExp.prototype.nothing, Object.isExtensible(r)); r.x = 1; print(Reflect.ownKeys(r).join()); 'use strict'; print((function () { 'use strict'; try { return delete r.lastIndex; } catch (e) { return e.name; } })(), r.lastIndex); for (var k in r) print(k);",
    r"var P = RegExp.prototype, on = [P, {}, undefined, 1, 'x', Object.create(/a/g), [], null, Symbol('q')]; for (var n of ['source', 'flags', 'global', 'hasIndices', 'sticky', 'unicodeSets', 'ignoreCase', 'multiline', 'dotAll', 'unicode']) for (var i = 0; i < on.length; i++) print(n, i, T(function () { return Object.getOwnPropertyDescriptor(P, n).get.call(on[i]); }));",
    r"var P = RegExp.prototype, on = [P, {}, undefined, 1, 'x', Object.create(/a/g), [], null, Symbol('q')]; for (var n of ['exec', 'test', 'toString', 'compile']) for (var i = 0; i < on.length; i++) print(n, i, T(function () { return P[n].call(on[i], 'a'); }));",
    r"print((function () { try { return new RegExp.prototype.exec('a'); } catch (e) { return e.name; } })(), (function () { try { new RegExp.escape('a'); } catch (e) { return e.name; } })()); print(RegExp.prototype.flags === '', RegExp.prototype.source, RegExp.prototype.global, RegExp.prototype + '');",
];

/// The constructor: what it takes a pattern from, flags, subclasses, `source` and `toString`, `compile`, `escape`.
const CONSTRUCT: &[&str] = &[
    r"var on = [undefined, null, '', 'a', 1, true, {}, [], ['a', 'b'], '/', '\\/', '[/]', '[\\]/]/', '\n', '\\\n', '\r\u2028\u2029', '\\\u2028', 'a/b/c', '\\\\/', '(?:)', '\ud83d']; for (var i = 0; i < on.length; i++) { print(i, T(function () { return new RegExp(on[i]).source; }), T(function () { return String(RegExp(on[i], 'g')); }), T(function () { return new RegExp(new RegExp(on[i]).source).source === new RegExp(on[i]).source; })); }",
    r"var on = [undefined, null, '', 'g', 'gimsuyd', 'yusmigd', 'v', 'uv', 'gg', 'x', 'G', ' g', 1, {}, [], ['g'], 'dgimsvy', '\u0131']; for (var i = 0; i < on.length; i++) { var r; print(i, T(function () { r = new RegExp('a', on[i]); return [r.flags, r.global, r.ignoreCase, r.multiline, r.dotAll, r.unicode, r.sticky, r.hasIndices, r.unicodeSets].join(); })); print(T(function () { return RegExp(/b/m, on[i]).flags; })); }",
    r"var a = /x/gi; a.lastIndex = 3; print(RegExp(a) === a, new RegExp(a) === a, new RegExp(a) + '', new RegExp(a).lastIndex, RegExp(a, 'm') + '', RegExp(a, undefined) === a, RegExp(a, '') + ''); a.constructor = Object; print(RegExp(a) === a, RegExp(a) + ''); var like = {constructor: RegExp, source: 'y', flags: 'm'}; like[Symbol.match] = true; print(RegExp(like) === like, new RegExp(like) + '', RegExp(like, 'g') + ''); a = /z/; a[Symbol.match] = false; print(RegExp(a) === a, RegExp(a) + ''); Object.defineProperty(a, 'source', {value: 'other'}); print(new RegExp(a) + '', String(a));",
    r"var log = []; function L(n, v) { return {toString: function () { log.push(n); return v; }}; } print(new RegExp(L('p', 'a'), L('f', 'g')) + '', log.join()); log = []; print(T(function () { return new RegExp(L('p', '('), L('f', 'gg')); }), log.join()); log = []; var like = {get constructor() { log.push('constructor'); return 1; }, get source() { log.push('source'); return 's'; }, get flags() { log.push('flags'); return 'i'; }, get [Symbol.match]() { log.push('match'); return 1; }}; print(RegExp(like) + '', log.join()); log = []; print(new RegExp(like, 'm') + '', log.join()); print(T(function () { return new RegExp(Symbol('s')); }), T(function () { return new RegExp('a', Symbol('s')); }));",
    r"class A extends RegExp { constructor(p, f) { super(p, f); this.own = 1; } get twice() { return this.source + this.source; } } var a = new A('b+', 'g'); print(a.twice, a.own, a instanceof A, a instanceof RegExp, a + '', a.exec('abbb')[0], a.lastIndex, Reflect.ownKeys(a).join(), Object.prototype.toString.call(a), A[Symbol.species] === A); function F() {} F.prototype = null; print(Object.getPrototypeOf(Reflect.construct(RegExp, ['a'], F)) === RegExp.prototype); var log = []; var B = function () {}.bind(); Object.defineProperty(B, 'prototype', {get: function () { log.push('proto'); return Array.prototype; }}); var c = Reflect.construct(RegExp, [{toString: function () { log.push('pattern'); return 'a'; }}], B); print(log.join(), Object.getPrototypeOf(c) === Array.prototype);",
    r"var r = /a/g; r.lastIndex = 5; print(r.compile('b', 'i') === r, r + '', r.lastIndex, r.exec('aB').index); print(r.compile(/c/m) + '', T(function () { return r.compile(/c/m, 'g'); }), r + ''); print(r.compile() + '', r.compile(undefined, undefined) + '', r.compile(null) + ''); print(T(function () { return r.compile('('); }), r + ''); Object.freeze(r); print(T(function () { return r.compile('q'); }), r + ''); class A extends RegExp {} var a = new A('x'); print(T(function () { return a.compile('y') + ''; }));",
    r"var s = ''; for (var i = 0; i < 128; i++) s += String.fromCharCode(i); print(JSON.stringify(RegExp.escape(s))); for (var c of ['', 'a', 'Z', '0', '9', '_', '-a', '\xa0', '\u2028x', '\ufeff', '\u3000', '\ud83d', '\udc38', '\u{1f438}', '\u{1f438}a', 'a\ud83d', 'foo.bar', '\u00e9a', '\u1680']) print(JSON.stringify(RegExp.escape(c))); var on = [undefined, null, 1, {}, ['a'], Symbol()]; for (var x of on) print(T(function () { return RegExp.escape(x); }));",
    r"print(T(function () { return RegExp('['); }), T(function () { return new RegExp('a**', 'g'); }), T(function () { return new RegExp('(?<a>x)(?<a>y)'); }), T(function () { return new RegExp('\\u{110000}', 'u'); }), T(function () { return new RegExp('a/b(', 'gi'); }), T(function () { return new RegExp('\n('); }), T(function () { return new RegExp('x', 'xx'); }), T(function () { return new RegExp('(', 'xx'); }), T(function () { return new RegExp('\ud83d(', 'u').length; })); try { RegExp('('); } catch (e) { print(e instanceof SyntaxError, Object.getPrototypeOf(e) === SyntaxError.prototype); }",
    r"var r = /a/; print(r.source = 1, r.flags = 'g', r.global = true, r + ''); (function () { 'use strict'; print((function () { try { r.source = 1; } catch (e) { return e.name; } })()); })(); Object.defineProperty(r, 'flags', {value: 'zz'}); print(r + '', String(r) === r.toString(), RegExp.prototype.toString.call({source: 'a', flags: 'b'}), RegExp.prototype.toString.call({source: null, flags: 1})); var log = []; RegExp.prototype.toString.call({get flags() { log.push('flags'); return ''; }, get source() { log.push('source'); return ''; }}); print(log.join());",
    r"var log = [], o = {}; for (let n of ['hasIndices', 'global', 'ignoreCase', 'multiline', 'dotAll', 'unicode', 'unicodeSets', 'sticky']) Object.defineProperty(o, n, {get: function () { log.push(n); return n.length % 2 ? 'x' : 0; }}); var flags = Object.getOwnPropertyDescriptor(RegExp.prototype, 'flags').get; print(flags.call(o), log.join()); print(flags.call({global: 1, sticky: [], unicode: ''}));",
];

/// `exec` and `test`: the result, `lastIndex` in every form, `indices`, groups, and a program's own `exec`.
const EXEC: &[&str] = &[
    r"print(M(/b(c)?(d)?/.exec('abd'))); print(M(/(?<x>b)(?<y>c)?/d.exec('ab'))); print(M(/x/.exec('ab')), M(/(?:)/.exec(''))); print(M(/(a)|(b)/dg.exec('b'))); print(M(/(?<b>a)|(?<a>b)|(?<b>c)/.exec('c')), M(/(?<b>a)|(?<a>b)|(?<b>c)/d.exec('b')));",
    r"var m = /(?<x>a)(b)?/d.exec('za'); for (var n of Reflect.ownKeys(m)) print(n, D(m, n)); for (var n of Reflect.ownKeys(m.indices)) print(n, D(m.indices, n)); print(Object.getPrototypeOf(m.groups), D(m.groups, 'x'), Object.getPrototypeOf(m.indices.groups), Array.isArray(m), Array.isArray(m.indices), Array.isArray(m.indices[0]), m.length, 2 in m, m[2]); m = /a/.exec('a'); print('groups' in m, m.groups, 'indices' in m);",
    r"var r = /a/g, s = 'aba'; print(r.exec(s).index, r.lastIndex, r.exec(s).index, r.lastIndex, r.exec(s), r.lastIndex); r = /a/y; print(M(r.exec(s)), r.lastIndex, r.exec(s), r.lastIndex); r = /a/; r.lastIndex = 2; print(r.exec(s).index, r.lastIndex); r = /$/g; print(r.exec('ab').index, r.lastIndex, r.exec('ab').index, r.lastIndex); r.lastIndex = 3; print(r.exec('ab'), r.lastIndex);",
    r"var on = [undefined, null, '1', '1.9', -1, -0, NaN, Infinity, 2, 4294967296, 1e20, {valueOf: function () { return 1; }}, [1], true]; for (var i = 0; i < on.length; i++) for (var f of ['g', 'y', '']) { var r = new RegExp('a', f); r.lastIndex = on[i]; var m = r.exec('aaa'); print(i, f, m && m.index, typeof r.lastIndex, String(r.lastIndex)); }",
    r"var log = [], r = /a/; r.lastIndex = {valueOf: function () { log.push('last'); return 0; }}; r.exec({toString: function () { log.push('string'); return 'a'; }}); print(log.join(), typeof r.lastIndex); r = /a/g; r.lastIndex = {valueOf: function () { r.compile('b'); return 0; }}; print(M(r.exec('ab'))); r = /a/g; r.lastIndex = Symbol(); print(T(function () { return r.exec('a'); })); print(M(/undefined/.exec()), M(/null/.exec(null)), T(function () { return /a/.exec(Symbol('a')); }));",
    r"var r = /a/g; Object.defineProperty(r, 'lastIndex', {writable: false, value: 0}); print(T(function () { return r.exec('a'); }), T(function () { return r.exec('b'); }), r.lastIndex); r = Object.freeze(/a/); print(T(function () { return M(r.exec('a')); }), T(function () { return r.exec('b'); })); r = Object.freeze(/a/y); print(T(function () { return r.test('b'); }));",
    r"print(/a/.test('cba'), /a/.test(), /undefined/.test(), /a/.test({toString: function () { return 'a'; }})); var r = /a/; r.exec = function (s) { print('own', s); return {}; }; print(r.test(5)); r.exec = function () { return null; }; print(r.test('a')); r.exec = 5; print(r.test('a')); r.exec = function () { return 5; }; print(T(function () { return r.test('a'); })); r.exec = undefined; print(r.test('b')); print(T(function () { return RegExp.prototype.test.call({exec: function (s) { return [s]; }}, 1); }), T(function () { return RegExp.prototype.test.call({exec: function () { throw new RangeError('own'); }}); }));",
    r"var s = 'x\u{1f438}y'; for (var f of ['g', 'gu', 'gv', 'y', 'uy']) for (var i of [0, 1, 3, 4]) { var r = new RegExp('.', f); r.lastIndex = i; var m = r.exec(s); print(f, i, m && [m.index, m[0].length], r.lastIndex); }",
    r"var m = /(a)(b)?/.exec('a'), n = /(a)(b)?/.exec('a'); print(m !== n, m.groups === n.groups); m[0] = 'changed'; m.index = 9; print(n[0], n.index, Object.keys(m).join()); m.length = 1; print(m.length, m[1], m.input); function f() { return /x/g; } print(f() === f(), f().lastIndex); var a = []; for (var i = 0; i < 3; i++) { var r = /q/g; r.lastIndex++; a.push(r); } print(a[0] === a[1], a.map(function (r) { return r.lastIndex; }).join());",
    r"var s = 'k=1;kk=22;k3=3', r = /(\w+)=(\d+)/g, m, o = []; while ((m = r.exec(s))) o.push(m[1] + ':' + m[2] + '@' + m.index + '-' + r.lastIndex); print(o.join(' ')); var long = 'ab'.repeat(5000) + 'c'; print(/(?:ab)+c$/.test(long), /^(a|b)*c$/.exec(long)[1], /c/.exec(long).index, /b{3}/.test(long)); print(/\xe9/i.test('\xc9'), /\u0430/i.test('\u0410'), /[^\x00-\x7f]/.exec('ab\u4e00c').index);",
    r"Object.defineProperty(Array.prototype, '1', {set: function () { print('set'); }, configurable: true}); Object.defineProperty(Object.prototype, 'index', {set: function () { print('set index'); }, configurable: true}); var m = /(a)/d.exec('a'); print(m[1], m.index, m.indices[1].join()); print(D(m, '1'), D(m, 'index'));",
];

/// What the constructor remembers of the last match.
const STATICS: &[&str] = &[
    r"function S() { return JSON.stringify([RegExp.input, RegExp.$_, RegExp.lastMatch, RegExp['$&'], RegExp.lastParen, RegExp['$+'], RegExp.leftContext, RegExp['$`'], RegExp.rightContext, RegExp[`$'`], RegExp.$1, RegExp.$2, RegExp.$3, RegExp.$9]); } print(S()); /b(c)(d)?/.exec('abcde'); print(S()); /x/.exec('zz'); print(S()); /(1)(2)(3)(4)(5)(6)(7)(8)(9)(0)(z)?/.test('1234567890'); print(S(), RegExp.$8); /q/.test('q'); print(S()); /(a)(b)?/.test('a'); print(S());",
    r"function S() { return JSON.stringify([RegExp.input, RegExp.$_, RegExp.lastMatch, RegExp.$1, RegExp.leftContext]); } /(b)/.exec('ab'); RegExp.input = 'own'; print(S()); RegExp.$_ = 5; print(S(), typeof RegExp.input); RegExp.$1 = 'x'; RegExp.lastMatch = 'x'; RegExp['$&'] = 1; print(S()); print(T(function () { RegExp.input = Symbol(); }), S()); RegExp.input = {toString: function () { return 'obj'; }}; print(S()); /c/.exec('c'); print(S());",
    r"function g(n) { return Object.getOwnPropertyDescriptor(RegExp, n); } /(x)y/.exec('axyb'); for (var n of ['input', '$_', 'lastMatch', '$&', 'lastParen', '$+', 'leftContext', '$`', 'rightContext', '$\'', '$1', '$2']) { print(n, T(function () { return g(n).get.call({}); }), T(function () { return g(n).get.call(undefined); }), T(function () { return g(n).set.call({}, 'z'); })); } class A extends RegExp {} new A('(y)').exec('xyz'); print(RegExp.$1, A.$1, RegExp.leftContext); print(g('$1').get === g('$2').get, g('input').get === g('$_').get);",
    r"/(a)/.exec('a'); var r = /(b)/; r.exec = function () { return null; }; r.test('b'); print(RegExp.$1); new RegExp('(c)'); print(RegExp.$1); /(d)/g.exec('xd'); print(RegExp.$1, RegExp.leftContext); try { /(e)/.exec({toString: function () { throw 1; }}); } catch (e) {} print(RegExp.$1); var y = /(\u{1f438})/u; y.exec('-\u{1f438}+'); print(RegExp.$1 === '\u{1f438}', RegExp.leftContext, RegExp.rightContext);",
];

/// Literals: when their mistakes are found, one object for each time, and every place a literal can stand.
const LITERALS: &[&str] = &[
    r"print(/a/.source, /\//.source, /[/]/.source, /a\/b/gi + '', /\u0061/.source, /\n/.source, /(?:)/.source, /=/ + '', [/=/, / /g].join(' ')); print(/\u{61}/u.test('a'), /[\ud83d-\udc38]/.source.length, /\d+(?=%)/.exec('50%')[0]);",
    r"function f(r) { return r || /d/g; } var o = {a: /b/, [/k/]: 1}, x = 4, g = 2; print(o.a + '', Object.keys(o).join(), f() + '', f(/e/) + ''); print(x /2/ g, x / /2/.exec('2')[0]); print(typeof /a/, !/a/, /a/ == /a/, /a/ + /b/, `${/c/}`, (/a/, /b/) + ''); switch (1) { case 1: print(/z/ + ''); } var h = () => /arrow/; print(h().source, h() === h());",
    r"var n = 0; for (var i = 0; i < 4; i++) { if (/a/g.test('a')) n++; } print(n); var seen = []; for (var i = 0; i < 2; i++) { var r = /a/; r.i = i; seen.push(r); } print(seen[0].i, seen[1].i, seen[0] === seen[1]); class C { static p = /static/; q = /field/; m(d = /default/) { return d; } } print(C.p + '', new C().q + '', new C().m() + '', new C().q === new C().q);",
    r"RegExp = function () { print('called'); }; print(/a/ instanceof RegExp, Object.prototype.toString.call(/a/), /a/.exec('ba').index); var P = Object.getPrototypeOf(/a/); P.extra = 'yes'; print(/b/.extra); Object.defineProperty(P, 'lastIndex', {value: 9}); print(/b/.lastIndex);",
    "print('before'); /(/;",
    "print('before'); function never() { return /a**/; }",
    "print('before'); if (false) /[b-a]/;",
    "print('before'); var r = /a/gg;",
    "print('before'); var r = /\\u{110000}/u;",
    "print('before'); () => /(?<a>.)(?<a>.)/;",
];

/// `[Symbol.match]`, `[Symbol.matchAll]`, `[Symbol.replace]`, `[Symbol.search]`, `[Symbol.split]` and `String.prototype` dispatch.
const METHODS: &[&str] = &[
    r"var P = RegExp.prototype; print(Reflect.ownKeys(P).map(String).join(',')); for (var s of [Symbol.match, Symbol.matchAll, Symbol.replace, Symbol.search, Symbol.split]) { print(String(s), D(P, s), (function () { try { new P[s](); } catch (e) { return e.name; } })()); for (var v of [undefined, null, 1, 'a', true, Symbol('x')]) print(String(s), typeof v, T(function () { return P[s].call(v, 'a', 'b'); })); } var it = /a/g[Symbol.matchAll]('a'), IP = Object.getPrototypeOf(it); print(Object.getPrototypeOf(IP) === Iterator.prototype, Reflect.ownKeys(IP).map(String).join(','), D(IP, 'next'), D(IP, Symbol.toStringTag)); for (var v of [{}, null, 1, undefined, IP]) print('iter', typeof v, T(function () { return IP.next.call(v); }));",
    r"print(M('abc'.match(/b/)), 'abc'.match(/z/), JSON.stringify('ababa'.match(/a/g)), 'xyz'.match(/a/g)); var r = /a/g; r.lastIndex = 4; print(JSON.stringify(r[Symbol.match]('aba')), r.lastIndex); print(JSON.stringify('a\u{1f438}b'.match(/(?:)/g)), JSON.stringify('a\u{1f438}b'.match(/(?:)/gu)), JSON.stringify('a\u{1f438}b'.match(/(?:)/gv))); var r2 = /a/y; r2.lastIndex = 1; print(M(r2[Symbol.match]('ba')), r2.lastIndex); print(M('abc'.match('b')), M('abc'.match()), M('null'.match(null)), M('abc'.match({toString: function () { return 'b'; }}))); var r3 = /abc/; r3[Symbol.match] = null; print(JSON.stringify('x/abc/y'.match(r3)), 'abc'.match(r3));",
    r"var log = []; var o = {get flags() { log.push('flags'); return 'g'; }, get global() { log.push('global'); return true; }, set lastIndex(v) { log.push('set:' + v); }, get lastIndex() { log.push('get'); return 0; }, exec: function (s) { log.push('exec:' + s); return log.length < 5 ? {0: ''} : null; }}; print(JSON.stringify(RegExp.prototype[Symbol.match].call(o, 'a')), log.join()); print(T(function () { return RegExp.prototype[Symbol.match].call({flags: '', exec: function () { return 5; }}, 'a'); })); var ro = /a/g; Object.defineProperty(ro, 'lastIndex', {writable: false, value: 0}); print(T(function () { return 'a'.match(ro); })); var saved = RegExp.prototype[Symbol.match]; RegExp.prototype[Symbol.match] = function (s) { return ['custom', s, this.source]; }; print(JSON.stringify('hi'.match('x'))); RegExp.prototype[Symbol.match] = 5; print(T(function () { return 'hi'.match('x'); })); RegExp.prototype[Symbol.match] = saved;",
    r"var r = /a(b)?/g; r.lastIndex = 1; var out = []; for (var m of 'abaa'.matchAll(r)) out.push([m[0], m[1], m.index]); print(JSON.stringify(out), r.lastIndex); var it = /a/[Symbol.matchAll]('aaa'); print(M(it.next().value), JSON.stringify(it.next()), JSON.stringify(it.next())); print(JSON.stringify(Array.from('a\u{1f438}b'.matchAll(/(?:)/gu)).map(function (m) { return m.index; })), JSON.stringify(Array.from('a\u{1f438}b'.matchAll(/(?:)/g)).map(function (m) { return m.index; }))); print(JSON.stringify(Array.from('ab'.matchAll()).map(function (m) { return [m[0], m.index]; })), JSON.stringify(Array.from('anullb'.matchAll(null)).map(function (m) { return [m[0], m.index]; }))); print(JSON.stringify('abc'.matchAll('b').map(function (m) { return m[0] + '@' + m.index; }).toArray()));",
    r"print(T(function () { return 'a'.matchAll(/a/); }), T(function () { return 'a'.matchAll({[Symbol.match]: true, flags: ''}); }), T(function () { return 'a'.matchAll({[Symbol.match]: true, flags: null}); })); var r = /abc/g; r[Symbol.matchAll] = null; print(JSON.stringify(Array.from('x/abc/gy'.matchAll(r)).map(function (m) { return m[0]; }))); var seen = []; class Sub extends RegExp { static get [Symbol.species]() { seen.push('species'); return function (p, f) { seen.push(String(p) + ':' + f); return new RegExp(p, f); }; } } print(Array.from('aba'.matchAll(new Sub('a', 'g'))).length, seen.join()); print(T(function () { var x = /a/g; x.constructor = 1; return x[Symbol.matchAll]('a'); })); print(T(function () { var x = /a/g; x.constructor = {[Symbol.species]: 1}; return x[Symbol.matchAll]('a'); }));",
    r"print('a-b-c'.replace(/-/, '+'), 'a-b-c'.replace(/-/g, '+'), 'a-b-c'.replaceAll(/-/g, '+'), T(function () { return 'a-b'.replaceAll(/-/, '+'); })); print('ab'.replace(/(a)(b)/, '$$|$&|$`|$' + '\'' + '|$0|$00|$01|$1|$02|$2|$03|$3|$10|$12|$20|$99')); print('abcdefghijkl'.replace(/(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)(k)(l)/, '$0|$00|$01|$1|$10|$12|$13|$99')); print('ab'.replace(/(a)(z)?/, '[$1][$2][$3]')); print('xy'.replace(/(?<first>x)(?<second>y)?/, '$<first>-$<second>-$<missing>-$<>-$<unclosed')); print('xy'.replace(/(x)/, '$<no_groups>')); print('a\u{1f438}b'.replace(/(?:)/gu, '|'), 'a\u{1f438}b'.replace(/(?:)/g, '|'));",
    r"var calls = []; print('a1b22'.replace(/([a-z])(\d+)/g, function () { calls.push(Array.prototype.slice.call(arguments)); return arguments[2] + arguments[1]; }), JSON.stringify(calls)); calls = []; print('k=1'.replace(/(?<k>\w+)=(?<v>\d+)/, function () { calls.push(Array.prototype.slice.call(arguments)); return 'ok'; }), JSON.stringify(calls)); var strictThis; 'a'.replace(/a/, function () { 'use strict'; strictThis = this; return 'b'; }); print(strictThis); print(T(function () { return RegExp.prototype[Symbol.replace].call({flags: '', exec: function () { return {0: 'a', index: 0, length: 1, groups: null}; }}, 'a', '$<a>'); })); print(RegExp.prototype[Symbol.replace].call({flags: '', exec: function () { return {0: 'a', index: 0, length: 1, groups: {get a() { return 42; }}}; }}, 'a', '$<a>')); var step = 0; print(RegExp.prototype[Symbol.replace].call({flags: 'g', exec: function () { step++; if (step === 1) return {0: 'bc', index: 1, length: 1}; if (step === 2) return {0: 'b', index: 1, length: 1}; if (step === 3) return {0: 'd', index: 3, length: 1}; return null; }}, 'abcd', 'X'));",
    r"print('a-b'.search(/-/), 'abc'.search(/z/), 'abc'.search('b'), 'abc'.search(), 'null'.search(null), 'abc'.search({[Symbol.search]: null})); var r = /b/g; r.lastIndex = 5; print('abc'.search(r), r.lastIndex); var ro = /a/; Object.defineProperty(ro, 'lastIndex', {writable: false, value: 0}); print('ba'.search(ro)); var ro2 = /a/; Object.defineProperty(ro2, 'lastIndex', {writable: false, value: 2}); print(T(function () { return 'ba'.search(ro2); })); var rneg = /a/; rneg.lastIndex = -0; print('a'.search(rneg), Object.is(rneg.lastIndex, -0)); print(RegExp.prototype[Symbol.search].call({lastIndex: 0, exec: function () { return {index: 'custom'}; }}, 'a')); var rnull = /abc/; rnull[Symbol.search] = null; print('x/abc/y'.search(rnull), 'abc'.search(rnull));",
    r"print(JSON.stringify('a-b-c'.split(/-/)), JSON.stringify('a-b-c'.split(/-/, 0)), JSON.stringify('a-b-c'.split(/-/, 2)), JSON.stringify('a-b-c'.split(/(-)/, 3)), JSON.stringify('a-b-c'.split(/(x)?-(y)?/))); print(JSON.stringify(''.split(/(?:)/)), JSON.stringify(''.split(/a/)), JSON.stringify(''.split(/a?/))); print(JSON.stringify('ab'.split(/(?:)/)), JSON.stringify('a\u{1f438}b'.split(/(?:)/u)), JSON.stringify('a\u{1f438}b'.split(/(?:)/)), JSON.stringify('ab'.split(/^/)), JSON.stringify('ab'.split(/$/))); var seen = []; var r = /-/i; r.constructor = {[Symbol.species]: function (p, f) { seen.push(f); return new RegExp(p, f); }}; print(JSON.stringify('a-b'.split(r)), seen.join()); var ry = /-/y; ry.constructor = {[Symbol.species]: function (p, f) { seen.push(f); return new RegExp(p, f); }}; print(JSON.stringify('a-b'.split(ry)), seen.join());",
];

fn programs(list: &[&str]) -> Vec<String> {
    list.iter().map(|program| format!("{HELP}{program}")).collect()
}

#[test]
fn the_objects_have_chromes_shape() {
    as_chrome("REGEXP_SHAPE", programs(SHAPE));
}

#[test]
fn the_constructor_answers_as_chrome() {
    as_chrome("REGEXP_CONSTRUCT", programs(CONSTRUCT));
}

#[test]
fn exec_and_test_answer_as_chrome() {
    as_chrome("REGEXP_EXEC", programs(EXEC));
}

#[test]
fn the_constructor_remembers_the_last_match() {
    as_chrome("REGEXP_STATICS", programs(STATICS));
}

#[test]
fn literals_answer_as_chrome() {
    as_chrome("REGEXP_LITERALS", programs(LITERALS));
}

#[test]
fn symbol_methods_answer_as_chrome() {
    as_chrome("REGEXP_METHODS", programs(METHODS));
}

/// `split`, `match`, `replace` and `search` where a regular expression, its prototype, or what `split` constructs is not
/// what the realm made, or stops being it on the way: no shorter way of this engine may show. `ALL` uses all four and says
/// what each gave, what `lastIndex` is then and what the constructor remembers.
const CHANGED_HELP: &str = "function S() { return JSON.stringify([RegExp.input, RegExp.lastMatch, RegExp.lastParen, RegExp.leftContext, RegExp.rightContext, RegExp.$1, RegExp.$2, RegExp.$9]); }
function J(v) { return JSON.stringify(v, function (k, v) { return v === undefined ? 'undefined' : v; }); }
function ALL(make, text, by) { var on = {split: function (r) { return text.split(r); }, limited: function (r) { return text.split(r, 2); }, match: function (r) { return text.match(r); }, replace: function (r) { return text.replace(r, by === undefined ? '[$&|$1]' : by); }, called: function (r) { var seen = []; return [text.replace(r, function () { seen.push([].slice.call(arguments), S()); return seen.length; }), seen]; }, search: function (r) { return text.search(r); }, test: function (r) { return r.test(text); }};
  for (var n in on) { /(z)/.exec('yzx'); var r = make(); print(n, T(function () { return J(on[n](r)); }), String(r.lastIndex), S()); } }
";

const CHANGED: &[&str] = &[
    r"var log = []; ALL(function () { var r = /(b)/g; r.exec = function (s) { log.push(s); return RegExp.prototype.exec.call(this, s); }; return r; }, 'abcb'); print(log.length);",
    r"var E = RegExp.prototype.exec, n = 0; RegExp.prototype.exec = function (s) { n++; return E.call(this, s); }; ALL(function () { return /(b)/g; }, 'abcb'); print(n); RegExp.prototype.exec = E; n = 0; ALL(function () { return /(b)/g; }, 'abcb'); print(n);",
    r"delete RegExp.prototype.exec; ALL(function () { return /(b)/g; }, 'abcb'); RegExp.prototype.exec = 5; ALL(function () { return /(b)/; }, 'abcb');",
    r"var E = RegExp.prototype.exec, n = 0; Object.defineProperty(RegExp.prototype, 'exec', {get: function () { n++; return E; }}); ALL(function () { return /(b)/g; }, 'abcb'); print(n);",
    r"var E = RegExp.prototype.exec; Object.defineProperty(RegExp.prototype, 'exec', {get: E}); ALL(function () { return /(b)/g; }, 'abcb');",
    r"var F = Object.getOwnPropertyDescriptor(RegExp.prototype, 'flags').get; Object.defineProperty(RegExp.prototype, 'flags', {value: F}); ALL(function () { return /(b)/g; }, 'abcb');",
    r"for (let name of ['hasIndices', 'global', 'ignoreCase', 'multiline', 'dotAll', 'unicode', 'unicodeSets', 'sticky', 'flags']) { print(name); var was = Object.getOwnPropertyDescriptor(RegExp.prototype, name), n = 0; Object.defineProperty(RegExp.prototype, name, {get: function () { n++; return name === 'flags' ? 'g' : name === 'global'; }, configurable: true}); ALL(function () { return /(b)/g; }, 'abcb'); print(n); Object.defineProperty(RegExp.prototype, name, was); }",
    r"for (let name of ['hasIndices', 'global', 'unicode', 'sticky', 'flags', 'constructor', Symbol.match]) { print(String(name)); var log = []; ALL(function () { var r = /(b)/g; Object.defineProperty(r, name, {get: function () { log.push(1); return name === 'flags' ? 'g' : name === 'constructor' ? undefined : true; }}); return r; }, 'abcb'); print(log.length); }",
    r"var was = Object.getOwnPropertyDescriptor(RegExp, Symbol.species), log = []; Object.defineProperty(RegExp, Symbol.species, {get: function () { log.push('species'); return function (r, f) { log.push(f); return new RegExp('c', f); }; }, configurable: true}); ALL(function () { return /(b)/; }, 'abcb'); print(log.join()); Object.defineProperty(RegExp, Symbol.species, {value: null, configurable: true}); ALL(function () { return /(b)/; }, 'abcb'); Object.defineProperty(RegExp, Symbol.species, was); ALL(function () { return /(b)/; }, 'abcb');",
    r"RegExp.prototype.constructor = {}; ALL(function () { return /(b)/; }, 'abcb'); RegExp.prototype.constructor = 5; ALL(function () { return /(b)/; }, 'abcb'); RegExp.prototype.constructor = {[Symbol.species]: function (r, f) { print('made', f); return new RegExp('c', f); }}; ALL(function () { return /(b)/; }, 'abcb');",
    r"RegExp.prototype[Symbol.match] = false; print(J(RegExp.prototype[Symbol.split].call(/(b)/, 'abcb')), J('abcb'.replace(/(b)/g, '-')));",
    r"var log = []; class A extends RegExp { constructor(p, f) { super(p, f); log.push(f); } get flags() { log.push('flags'); return super.flags; } } ALL(function () { return new A('(b)', 'g'); }, 'abcb'); class B extends RegExp { exec(s) { var m = super.exec(s); if (m) m[0] = m[0] + '!'; return m; } } ALL(function () { return new B('(b)', 'g'); }, 'abcb'); class C extends RegExp {} ALL(function () { return new C('(b)', 'y'); }, 'bbcb'); print(log.join());",
    r"for (var proto of [{}, {__proto__: RegExp.prototype}, Array.prototype]) { for (var name of ['match', 'replace', 'search', 'split']) { var r = /(b)/g; Object.setPrototypeOf(r, proto); print(name, T(function () { return J(RegExp.prototype[Symbol[name]].call(r, 'abcb', '-')); })); } }",
    r"for (var flags of ['', 'g', 'y', 'gy', 'gu']) for (var at of [0, 1, -0]) for (var text of ['abcb', 'xyz', 'bab']) { print(flags, at, text); ALL(function () { var r = new RegExp('(b)', flags); Object.defineProperty(r, 'lastIndex', {value: at, writable: false}); return r; }, text); }",
    r"for (var flags of ['', 'g', 'y', 'gy']) for (var at of [1, -1, 2.9, NaN, '1', 99, Infinity, 4294967297, true, null]) { print(flags, at); ALL(function () { var r = new RegExp('(b)', flags); r.lastIndex = at; return r; }, 'bbcb'); }",
    r"for (let flags of ['', 'g', 'y']) { print(flags); let log = []; ALL(function () { var r = new RegExp('(b)', flags); r.lastIndex = {valueOf: function () { log.push('last'); return 1; }}; return r; }, 'abcb'); print(log.join()); ALL(function () { var r = new RegExp('(b)', flags); r.lastIndex = {valueOf: function () { r.compile('(c)', 'g'); return 1; }}; return r; }, 'abcbc'); ALL(function () { var r = new RegExp('(b)', flags); r.lastIndex = {valueOf: function () { throw new TypeError('last'); }}; return r; }, 'abcbc'); }",
    r"var r = /b/g; function Text(f) { return {toString: function () { f(); return 'abcbc'; }}; } for (let name of ['match', 'replace', 'search', 'split']) { for (let f of [function () { r.compile('(c)', 'g'); }, function () { r.lastIndex = 3; }, function () { r.exec = function () { return null; }; }, function () { Object.defineProperty(r, 'flags', {value: ''}); }]) { r = /b/g; print(name, T(function () { return J(RegExp.prototype[Symbol[name]].call(r, Text(f), '-')); }), r.lastIndex); } } r = /b/g; print('abcbc'.replace(r, {toString: function () { r.compile('c', 'g'); return '+'; }}), r.lastIndex);",
    r"var on = [undefined, null, 0, 1, 2, 3, 4, -1, 4294967296, 4294967297, 1.9, NaN, '2', 'x', true, {valueOf: function () { return 2; }}, Symbol('s'), 2n]; for (var r of [/-/, /(-)/, /(-)(x)?/y, /(?:)/, /(?:)/u]) for (var i = 0; i < on.length; i++) print(i, T(function () { return J('a-b-c'.split(r, on[i])); })); var r = /(-)/; print(J('a-b-c'.split(r, {valueOf: function () { r.compile('b'); r.exec = function () { return null; }; /(q)/.exec('q'); return 9; }})), r + '', S()); print(T(function () { return 'a'.split(/a/, {valueOf: function () { throw new RangeError('limit'); }}); }));",
];

/// Matches, their groups and where they are, in every combination of flags; what stands for what in a replacement.
const FOUND: &[&str] = &[
    r"for (var p of ['(b)', '(?:)', '^', '$', '\\b', 'b*', '(b)?', '(?=(b))', '(?<=(b))', '(a)|(b)', '\n', '[^]', '.']) for (var flags of ['', 'g', 'y', 'gy', 'm', 'gm', 'gu', 'giv']) for (var text of ['', 'b', 'abcb', 'a\nb\n']) { print(p, flags, J(text)); ALL(function () { return new RegExp(p, flags); }, text); }",
    r"for (var p of ['\\ud83d', '\\udc38', '\\ud83d\\udc38', '[\\ud83d\\udc38]', '(?:)', '.', '[^x]', 'a', '(?<=\\ud83d)', '\\udc38|a']) for (var flags of ['', 'g', 'y', 'u', 'gu', 'gv', 'uy', 'gi']) for (var text of ['\u{1f438}', 'a\u{1f438}\u{1f438}b', '\ud83d', '\udc38a', '\ud83d\ud83d\udc38\udc38']) { print(p, flags, J(text)); ALL(function () { return new RegExp(p, flags); }, text); }",
    r"for (var flags of ['g', 'gu', 'y', 'uy']) for (var at of [1, 2, 3, 4]) { print(flags, at); ALL(function () { var r = new RegExp('(.)', flags); r.lastIndex = at; return r; }, 'a\u{1f438}b'); }",
    r"for (var p of ['k', 's', '[k]', '\\u212a', '\\u017f', '\\u00e9', '\\u0430', '\\s', '\\w', '\\W', '[\\u00e0-\\u0110]']) for (var flags of ['g', 'gi', 'giu', 'giv']) { print(p, flags); var text = 'aKk\u212aSs\u017f\u00c9\u00e9\u0410\u0430 \u3000\u0100'; print(J(text.match(new RegExp(p, flags))), J(text.split(new RegExp(p, flags))), text.replace(new RegExp(p, flags), '-'), text.search(new RegExp(p, flags))); }",
    r"var T1 = ['$', '$$', '$$$', '$&', '$`', '$' + '\'', '$0', '$00', '$01', '$1', '$10', '$11', '$12', '$2', '$9', '$1$2', '$<', '$<n>', '$<n', '$<x>', '$<>', '$<\ud83d>', '$x', '$\u0101', '$-1', 'a$', '$1a', '$001', '\u{1f438}$&\u{1f438}', '']; for (var p of ['b', '(b)', '(?<n>b)', '(?<n>b)(?<x>q)?', '(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)(k)?', '(?:(?<n>a)|(?<n>b))', '()()(b)']) for (var flags of ['', 'g']) for (var t of T1) print(p, flags, J(t), J('zabcdefghijkbq'.replace(new RegExp(p, flags), t)));",
    r"var many = '(b)' + '()'.repeat(120); print('abc'.replace(new RegExp(many), '$1|$99|$100|$121')); 'abc'.replace(new RegExp(many, 'g'), function () { print(arguments.length, arguments[1], arguments[121], arguments[122], arguments[123]); }); print(J('abc'.split(new RegExp(many))).length, S());",
    r"var names = '(?<year>\\d+)-(?<month>\\d+)(?<rest>x)?'; 'on 2026-12 and 27-1x'.replace(new RegExp(names, 'g'), function (all, y, m, rest, at, text, groups) { print(all, y, m, rest, at, text, J(groups), Object.getPrototypeOf(groups), Reflect.ownKeys(groups).join(), D(groups, 'year')); groups.year = 5; }); 'ab'.replace(/(?:(?<n>a)|(?<n>b))/g, function () { print(J([].slice.call(arguments))); }); 'x'.replace(/(?<__proto__>x)/, function () { var g = arguments[4]; print(Object.getPrototypeOf(g), g.__proto__, Reflect.ownKeys(g).join()); });",
    r"for (var by of [undefined, null, 5, {}, [1, 2], Symbol('s'), true, function () {}, function () { return null; }, function () { return {toString: function () { return 'own'; }}; }, function () { return Symbol(); }, class {}, new Proxy(function () { return 'p'; }, {})]) print(T(function () { return 'abcb'.replace(/(b)/g, by); }), T(function () { return 'xyz'.replace(/(b)/g, by); }));",
];

/// What a function that replaces can see and do, and where its mistakes are.
const CALLED: &[&str] = &[
    r"var r = /(b)(c)?/g; r.lastIndex = 3; print('abcab'.replace(r, function (all) { print(all, r.lastIndex, S()); r.lastIndex = 2; return all + all; }), r.lastIndex, S()); r = /(b)/y; r.lastIndex = 1; print('abcab'.replace(r, function (all) { print(all, r.lastIndex, S()); r.lastIndex = 4; return 'x'; }), r.lastIndex);",
    r"var r = /b/g, n = 0; print('abcbc'.replace(r, function (all) { if (n++ === 0) { r.compile('c', 'g'); r.exec = function () { return null; }; delete RegExp.prototype.flags; } return n; }), n, r + '');",
    r"var r = /b/g; print('abcb'.replace(r, function (all, at) { return at + ':' + 'xbyb'.replace(r, function (inner, at) { return /(y)/.exec('xy')[1] + at; }) + S(); }), S());",
    r"var r = /(b)/g, n = 0; r.lastIndex = 7; print(T(function () { return 'abcbb'.replace(r, function () { if (++n === 2) throw new TypeError('second'); return ''; }); }), n, r.lastIndex, S()); print(T(function () { return 'abcbb'.replace(r, function () { return {toString: function () { throw new RangeError('text'); }}; }); }), r.lastIndex);",
    r"function names(e) { return e.stack.split('\n').slice(1, 6).map(function (l) { return l.trim().replace(/ ?\(?(<anonymous>|eval|about|https?|[^ ]*:\d+:\d+).*$/, ''); }).join('|'); } function thrower() { throw new Error('x'); } for (var r of [/b/, /b/g, /b/y]) { r.lastIndex = 0; try { 'bab'.replace(r, thrower); } catch (e) { print(names(e)); } try { 'bab'.replace(r, function () { return {toString: thrower}; }); } catch (e) { print(names(e)); } try { 'bab'.replace(r, {toString: thrower}); } catch (e) { print(names(e)); } try { 'bab'.split(r, {valueOf: thrower}); } catch (e) { print(names(e)); } } var f = Object.freeze(/b/g); try { 'bab'.match(f); } catch (e) { print(names(e)); } try { 'bab'.replace(f, ''); } catch (e) { print(names(e)); }",
    r"'use strict'; 'b'.replace(/b/, function () { print(this === undefined, typeof this, arguments.length); }); 'b'.replace(/b/, () => { print('arrow'); }); print('bbb'.replace(/b/g, String.prototype.toUpperCase.call.bind(String.prototype.toUpperCase)), 'b1b2'.replace(/b(\d)/g, Array), 'bb'.replace(/b/g, Math.max), 'abc'.replace(/b/, 'x'.concat.bind('x')));",
    r"Object.defineProperty(Array.prototype, '0', {set: function () { print('set 0'); }, get: function () { print('get 0'); }, configurable: true}); Object.defineProperty(Array.prototype, '1', {set: function () { print('set 1'); }, configurable: true}); Object.defineProperty(Object.prototype, 'groups', {get: function () { print('groups'); }, configurable: true}); print('abcb'.replace(/(b)/g, function (a, b) { return b + 1; }), 'abcb'.replace(/(b)/g, '$1$1'), 'abcb'.split(/(b)/).length, 'abcb'.match(/b/g).length);",
];

/// Random expressions and texts: what the four methods give, and give again when `exec` is a function of the program's.
fn random_programs() -> Vec<String> {
    let body = r"var P = ['a', 'b', 'k', 'ab', '\\n', '.', '\\s', '\\w', '\\b', '^', '$', '[ab]', '[^a]', '\\u00e9', '\\u0100', '\\u212a', '\\ud83d', '\\udc38', '\\ud83d\\udc38', '(?=a)', '(?!a)', '(?<=a)', '(?<n>a)', '\\1'], Q = ['', '', '', '*', '+', '?', '{2}', '*?', '{0}'], X = ['a', 'a', 'b', 'k', 'K', '\n', ' ', '\u00e9', '\u0100', '\u212a', '\ud83d', '\udc38', '\u{1f438}'], F = ['', 'g', 'y', 'gy', 'gi', 'gu', 'u', 'gm', 'giv', 'gs'], R = ['-', '[$&]', '$1$2', '$`$' + '\'', '$<n>', ''];
function dice(n) { seed ^= seed << 13; seed ^= seed >>> 17; seed ^= seed << 5; return (seed >>> 0) % n; } function one(l) { return l[dice(l.length)]; }
function pattern(d) { var s = ''; for (var i = dice(3); i >= 0; i--) { var p = d && !dice(4) ? (dice(2) ? '(' : '(?:') + pattern(d - 1) + ')' : one(P); s += p + (/^\(\?[=!<]|^[$^]|^\\b/.test(p) ? '' : one(Q)); } return dice(4) ? s : s + '|' + one(P); }
var E = RegExp.prototype.exec, own = function (s) { return E.call(this, s); }, done = 0;
while (done < 25) { var p = pattern(2), f = one(F), text = '', by = one(R), limit = one([undefined, undefined, 1, 3]), at = dice(4); for (var i = dice(12); i > 0; i--) text += one(X); try { new RegExp(p, f); } catch (e) { continue; } done++;
  var answers = [E, own].map(function (exec) { RegExp.prototype.exec = exec; var out = [], seen = []; [function (r) { return text.split(r, limit); }, function (r) { return text.match(r); }, function (r) { return text.replace(r, by); }, function (r) { return text.replace(r, function () { seen.push([].slice.call(arguments), S()); return '+'; }); }, function (r) { return text.search(r); }].forEach(function (use) { /(z)/.exec('yzx'); var r = new RegExp(p, f); r.lastIndex = at; out.push(use(r), r.lastIndex, S()); }); RegExp.prototype.exec = E; return J([out, seen]); });
  print(J(p), f, J(text), answers[0]); if (answers[0] !== answers[1]) print('DIFFERS', answers[1]); }";
    (1..=16).map(|n| format!("var seed = {};\n{body}", n * 7919)).collect()
}

/// Texts that get too long: one program, too slow to run with a collection at every allocation.
const LONG: &[&str] = &[
    r"var a = 'a'.repeat(1 << 15), n = 0; print(T(function () { return a.replace(/a/g, a).length; }), T(function () { return a.replace(/a/g, '$`$&').length; }), T(function () { return a.replace(/a/g, function () { n++; return a; }).length; }), n); var r = /(a)/g; r.lastIndex = 5; print(T(function () { return a.replace(r, '$1' + a).length; }), r.lastIndex, RegExp.$1, RegExp.leftContext.length); print(a.split(/(?:)/).length, a.split(/(a)/).length, a.match(/a/g).length, a.replace(/a/g, '').length, a.replace(/(a)(a)/g, '$2').length);",
];

fn changed(list: &[&str]) -> Vec<String> {
    list.iter().map(|program| format!("{HELP}{CHANGED_HELP}{program}")).collect()
}

#[test]
fn a_changed_expression_answers_as_chrome() {
    as_chrome("REGEXP_CHANGED", changed(CHANGED));
}

#[test]
fn matches_and_replacements_are_chromes() {
    as_chrome_unmoved("REGEXP_FOUND", changed(FOUND));
}

#[test]
fn a_function_that_replaces_sees_what_chrome_shows() {
    as_chrome("REGEXP_CALLED", changed(CALLED));
}

#[test]
fn random_expressions_answer_as_chrome() {
    as_chrome("REGEXP_RANDOM", random_programs().iter().map(|program| format!("{HELP}{CHANGED_HELP}{program}")).collect());
}

#[test]
fn texts_that_get_too_long_answer_as_chrome() {
    as_chrome_unmoved("REGEXP_LONG", changed(LONG));
}
