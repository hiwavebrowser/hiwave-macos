//! `RegExp`: its lists, and what must stop while it is not built. What a pattern matches is the matcher's business
//! (`crates/rustkit-js/tests/regex_chrome148.txt`); these lists ask for the objects around it.
use super::*;

/// What this part lacks must stop the program instead of answering. A program leaves the list when the part answers
/// it, and goes into a recorded list.
const MUST_STOP: &[&str] = &[
    "print('a-b'.split(/-/).length);",
    "print('a-b'.replace(/-/, ''));",
    "print('a-b'.match(/-/));",
    "print('a-b'.search(/-/));",
    "print(typeof RegExp.prototype[Symbol.replace]);",
    "print(Object.getOwnPropertyDescriptor(RegExp.prototype, Symbol.split));",
    "/a/[Symbol.match]('a');",
];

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
fn what_regexp_lacks_stops_the_program() {
    must_stop(MUST_STOP);
}
