//! `Array`: its own functions, the rest of its prototype, and every method against holes, accessors, inherited
//! elements, other kinds of object, lengths past an array's, refusing targets and callbacks that change the array.
use super::*;

/// What the programs here start with. `q` gives a value as text, a hole as `-`; `t` prints what a function answers or
/// throws; `spy` makes an object, or an array, whose elements and `length` say in `log` when they are read and
/// written.
const SHOW: &str = r#"function q(v, d) { d = d || 0; if (typeof v === 'string') return "'" + v + "'"; if (typeof v === 'symbol') return v.toString();
if (typeof v === 'function') return 'fn ' + v.name; if (v === 0 && 1 / v < 0) return '-0'; if (v === null || typeof v !== 'object') return '' + v;
if (d > 4) return '...'; if (v instanceof Error) return v.name + '(' + v.message + ')'; var s, i, k;
if (Array.isArray(v) && v.length < 40) { s = '['; for (i = 0; i < v.length; i++) s += (i ? ', ' : '') + (i in v ? q(v[i], d + 1) : '-'); return s + ']'; }
k = Object.keys(v); s = Array.isArray(v) ? 'array of ' + v.length + ' {' : '{'; for (i = 0; i < k.length; i++) s += (i ? ', ' : '') + k[i] + ': ' + q(v[k[i]], d + 1); return s + '}'; }
function t(f, l) { l = l === undefined ? '' : l + ' '; try { print(l + q(f())); } catch (e) { print(l + (e instanceof Error ? e.name + ': ' + e.message : 'thrown ' + q(e))); } }
var log = []; function said(l) { print((l === undefined ? '' : l + ' ') + log.join(' ')); log = []; }
function spy(o, target) { var to = target || {}; Object.keys(o).concat(Array.isArray(o) ? [] : ['length']).forEach(function (k, i, all) { if (all.indexOf(k) !== i) return; var v = o[k];
Object.defineProperty(to, k, {get: function () { log.push('get ' + k); return v; }, set: function (w) { log.push('set ' + k + '=' + q(w)); v = w; }, enumerable: k !== 'length', configurable: true}); }); return to; }
var A = Array.prototype;
"#;

pub(super) fn showing(programs: &[&str]) -> Vec<String> {
    programs.iter().map(|p| format!("{SHOW}{p}")).collect()
}

/// Names, their order, what each function says of itself, and the two well-known symbols.
const ARRAY_SHAPE: &[&str] = &[
    r#"print(Object.getOwnPropertyNames(Array).join(' ')); print(Object.getOwnPropertyNames(A).join(' ')); print(Object.getOwnPropertySymbols(Array).map(q).join(' '), Object.getOwnPropertySymbols(A).map(q).join(' '));"#,
    r#"Object.getOwnPropertyNames(A).forEach(function (n) { if (n === 'constructor' || n === 'length') return; var d = Object.getOwnPropertyDescriptor(A, n), f = d.value; print(n, f.name, f.length, d.writable, d.enumerable, d.configurable, 'prototype' in f, Object.getPrototypeOf(f) === Function.prototype, Object.getOwnPropertyNames(f).join()); });"#,
    r#"['isArray', 'from', 'of'].forEach(function (n) { var d = Object.getOwnPropertyDescriptor(Array, n), f = d.value; print(n, f.name, f.length, d.writable, d.enumerable, d.configurable, 'prototype' in f); try { new f([]); print('made'); } catch (e) { print(e.name); } });"#,
    r#"['at', 'concat', 'copyWithin', 'fill', 'find', 'findIndex', 'findLast', 'findLastIndex', 'lastIndexOf', 'pop', 'push', 'reverse', 'shift', 'unshift', 'slice', 'sort', 'splice', 'includes', 'indexOf', 'join', 'keys', 'entries', 'values', 'forEach', 'filter', 'flat', 'flatMap', 'map', 'every', 'some', 'reduce', 'reduceRight', 'toReversed', 'toSorted', 'toSpliced', 'with', 'toLocaleString', 'toString'].forEach(function (n) { try { new (A[n])(function () {}); print(n, 'made'); } catch (e) { print(n, e.name); } });"#,
    r#"var d = Object.getOwnPropertyDescriptor(Array, Symbol.species); print(typeof d.get, d.set, d.enumerable, d.configurable, d.get.name, d.get.length, d.get.call(5), Array[Symbol.species] === Array); class B extends Array {} print(B[Symbol.species] === B); Array[Symbol.species] = 1; print(Array[Symbol.species] === Array); (function () { 'use strict'; try { Array[Symbol.species] = 1; print('assigned'); } catch (e) { print(e.name); } })();"#,
    r#"var u = A[Symbol.unscopables], d = Object.getOwnPropertyDescriptor(A, Symbol.unscopables); print(d.writable, d.enumerable, d.configurable, Object.getPrototypeOf(u), Object.isExtensible(u), u === A[Symbol.unscopables]); Object.getOwnPropertyNames(u).forEach(function (n) { var d = Object.getOwnPropertyDescriptor(u, n); print(n, d.value, d.writable, d.enumerable, d.configurable); }); print(Object.getOwnPropertySymbols(u).length, 'concat' in u, 'with' in u);"#,
    r#"print(A.toString === Object.prototype.toString, A.toLocaleString === Object.prototype.toLocaleString, A[Symbol.iterator] === A.values, A.flat.name, A.with.name, Array.from.name); A.flat = 1; print([].flat, Object.keys(A).length); delete A.flat; print('flat' in []); Array.from = 2; print(Array.from); print(delete Array.from, 'from' in Array);"#,
    r#"print(typeof Object.getOwnPropertyDescriptors(A).flat.value); Object.freeze(A); var a = []; a.flat = 1; print(a.flat === A.flat, Object.keys(a).length); (function () { 'use strict'; try { A.flat = 1; print('assigned'); } catch (e) { print(e.name); } try { a.flat = 1; print('assigned'); } catch (e) { print(e.name); } })();"#,
    r#"print([].__lookupGetter__('flat'), A.__lookupSetter__('flat'), typeof Reflect.get([], 'flat'), typeof Reflect.getOwnPropertyDescriptor(A, 'flat').value); var r = {}; print(Reflect.set([], 'flat', 1, r), r.flat, Reflect.set({}, 'flat', 2, A), [].flat, Reflect.defineProperty(A, 'flat', {enumerable: true}), Object.assign({}, A).flat); A.__defineGetter__('flat', function () { return 3; }); print([].flat, typeof A.__lookupGetter__('flat'));"#,
    r#"Object.defineProperty(A, 'flat', {value: 1}); print([].flat, Object.getOwnPropertyDescriptor(A, 'flat').writable, Object.keys(A).length);"#,
];

const ARRAY_FROM: &[&str] = &[
    r#"t(function () { return Array.from([1, , 3]); }); t(function () { return Array.from([]); }); t(function () { return Array.from({length: 3, 0: 'a', 2: 'c'}); }); t(function () { return Array.from([1, 2, 3], function (v, i) { return v * 10 + i; }); }); t(function () { return Array.from({length: 3}, function (v, i) { return i * i; }); }); t(function () { return Array.from({length: 2.9, 0: 1, 1: 2, 2: 3}); }); t(function () { return Array.from([1, 2].entries()); });"#,
    r#"t(function () { return Array.from(); }); t(function () { return Array.from(null); }); t(function () { return Array.from(undefined, 5); }); t(function () { return Array.from(5); }); t(function () { return Array.from(true); }); t(function () { return Array.from(Symbol('s')); }); t(function () { return Array.from({}); }); t(function () { return Array.from(function (a, b) {}); }); t(function () { return Array.from({length: -1}); }); t(function () { return Array.from({length: NaN}); }); t(function () { return Array.from({length: '2'}); }); t(function () { return Array.from(-0); });"#,
    r#"[5, null, 'x', {}, [], Symbol('s'), true, -0, 1.5].forEach(function (f, i) { t(function () { return Array.from([1], f); }, i); t(function () { return Array.from({get length() { return 'read'; }}, f); }, i); }); t(function () { return Array.from([1], undefined); }); t(function () { return Array.from(null, 5); });"#,
    r#"[5, {}, 'x', true, null, undefined].forEach(function (m, i) { var o = {length: 2, 0: 'a'}; o[Symbol.iterator] = m; t(function () { return Array.from(o); }, i); });
[5, undefined, null, 'x', {}, {next: 5}, {next() { return 5; }}, {next() { return null; }}, {next() { return 'abc'; }}, {next() { return {done: true, value: 9}; }}].forEach(function (r, i) { t(function () { return Array.from({[Symbol.iterator]: function () { return r; }}); }, 'returns ' + i); });"#,
    r#"function it(n, extra) { return {[Symbol.iterator]: function () { var i = 0; return {next: function () { log.push('next'); return i < n ? {value: i++, done: false} : {done: true}; }, return: function (v) { log.push('return ' + arguments.length); if (extra) return extra(); return {}; }}; }}; }
t(function () { return Array.from(it(3)); }); said(); t(function () { return Array.from(it(3), function (v) { log.push('map ' + v); if (v === 1) throw new Error('map failed'); return v; }); }); said();
t(function () { return Array.from(it(3, function () { throw new Error('return failed'); }), function () { throw 'first'; }); }); said(); t(function () { return Array.from(it(3, function () { return 5; }), function () { throw 'first'; }); }); said();
t(function () { return Array.from.call(function () { throw new Error('made'); }, it(2)); }); said(); t(function () { return Array.from.call(function () { return Object.freeze({}); }, it(2)); }); said(); t(function () { return Array.from.call(function () { return Object.defineProperty({}, 1, {value: 5}); }, it(3)); }); said();"#,
    r#"function C() { this.args = arguments.length; this.first = arguments[0]; } t(function () { return Array.from.call(C, [7, 8]); }); t(function () { return Array.from.call(C, {length: 2, 0: 'x'}); }); print(Array.from.call(C, []) instanceof C); t(function () { return Array.from.call({}, [1]); }); t(function () { return Array.from.call(() => 1, [1]); }); t(function () { return Array.from.call(Object, [1, 2]); }); t(function () { return Array.from.call(undefined, [1, 2]); }); t(function () { return Array.from.call(Array, {length: 5}); });
class L extends Array {} var l = L.from([1, 2]); print(l instanceof L, l.length, Array.isArray(l)); var m = L.from({length: 3}, function () { return this.k; }, {k: 4}); print(m instanceof L, q(m));"#,
    r#"function S() { log.push('new ' + arguments.length); return spy({}, {}); } t(function () { return Array.from.call(S, spy({0: 'a', 1: 'b', length: 2}), function (v, i) { log.push('map ' + v + i); return v + i; }).length; }); said(); t(function () { return Array.from.call(S, ['x', 'y']).length; }); said();
var o = {}; Object.defineProperty(o, Symbol.iterator, {get: function () { log.push('get iterator'); return undefined; }}); Object.defineProperty(o, 'length', {get: function () { log.push('get length'); return {valueOf: function () { log.push('valueOf'); return 1; }}; }}); t(function () { return Array.from(o, function (v) { log.push('map'); return arguments.length; }); }); said(); t(function () { return Array.from(o, 5); }); said();"#,
    r#"t(function () { return Array.from([1, 2], function () { return this === undefined; }); }); t(function () { return Array.from([1], function () { 'use strict'; return this === undefined; }); }); t(function () { return Array.from([1], function () { return typeof this; }, 5); }); t(function () { return Array.from([1], function () { 'use strict'; return typeof this; }, 5); }); t(function () { return Array.from({length: 1}, function () { return arguments.length; }); }); var a = [1, 2, 3]; t(function () { return Array.from(a, function (v) { if (v === 1) a.push(9); return v; }); }); var b = {length: 3, 0: 'a', 1: 'b', 2: 'c'}; t(function () { return Array.from(b, function (v, i) { if (i === 0) { delete b[1]; b.length = 1; b[2] = 'changed'; } return v; }); });"#,
    r#"t(function () { return Array.from({length: 4294967296}); }); t(function () { return Array.from({length: Infinity}); }); t(function () { return Array.from.call(function () { return Object.freeze({length: 0}); }, {length: 0}); }); t(function () { return Array.from.call(function () { return Object.freeze([]); }, {length: 1}); }); t(function () { return Array.from.call(function () { return Object.defineProperty([], 'length', {writable: false}); }, [1]); }); t(function () { return Array.from.call(function () { return {set length(v) { throw new Error('length ' + v); }}; }, [1, 2]); }); t(function () { return Array.from.call(function () { return {get length() { return 1; }}; }, [1, 2]); });
t(function () { return Array.of.call(function () { return Object.freeze([]); }, 1); }); t(function () { return Array.of.call(function () { return Object.freeze({}); }); }); t(function () { return Array.of.call(function (n) { this.n = n; }, 1, 2, 3); });"#,
    r#"var AIP = Object.getPrototypeOf([].values()), next = AIP.next, calls = 0; AIP.next = function () { calls++; return next.call(this); }; t(function () { return Array.from([1, 2]); }); print(calls); AIP.next = next; var a = [1, 2]; a[Symbol.iterator] = function () { return [7, 8, 9].values(); }; t(function () { return Array.from(a); }); var saved = A[Symbol.iterator]; A[Symbol.iterator] = undefined; t(function () { return Array.from([1, , 2]); }); A[Symbol.iterator] = saved; (function () { t(function () { return 0; }); print(q(Array.from(arguments)), q(Array.from(arguments, function (v) { return v + 1; }))); })(5, 6);"#,
    r#"t(function () { return Array.from('ab'); }); t(function () { return Array.from(''); }); t(function () { return Array.from('a\ud83d\ude00b\ud83d').map(function (c) { return c.length + ':' + c.charCodeAt(0); }); }); t(function () { return Array.from(new String('xy'), function (c, i) { return c + i; }); }); t(function () { return Array.from('ab', 'c'); }); t(function () { return Array.from.call(function () { this.n = arguments.length; }, 'ab'); }); String.prototype[Symbol.iterator] = function () { 'use strict'; log.push(typeof this); return [1, 2][Symbol.iterator](); }; t(function () { return Array.from('zzz'); }); said(); String.prototype[Symbol.iterator] = undefined; t(function () { return Array.from('zzz'); }); String.prototype[Symbol.iterator] = 5; t(function () { return Array.from('zzz'); });"#,
];

const ARRAY_FROM_ORDER: &[&str] = &[
    r#"var o = {}; Object.defineProperty(o, Symbol.iterator, {get: function () { log.push('get iterator'); return function () { log.push('iterate'); return {get next() { log.push('get next'); var i = 0; return function () { log.push('next'); return i++ ? {done: true} : {get done() { log.push('done'); return false; }, get value() { log.push('value'); return 'v'; }}; }; }, return: function () { log.push('return'); return {}; }}; }; }});
t(function () { return Array.from.call(function () { log.push('new ' + arguments.length); }, o); }); said(); t(function () { return Array.from.call(function () { log.push('new'); throw new Error('made'); }, o); }); said(); t(function () { return Array.from(o, 5); }); said(); t(function () { return Array.from(o, function () { log.push('map ' + arguments.length); throw 'map'; }); }); said();"#,
    r#"[function () { return {get value() { throw new Error('value'); }}; }, function () { return {get done() { throw new Error('done'); }}; }, function () { return 7; }, function () { throw new Error('next'); }].forEach(function (next, i) { t(function () { return Array.from({[Symbol.iterator]: function () { return {next: next, return: function () { log.push('closed'); }}; }}); }, i); said(); });"#,
];

const ARRAY_FLAT: &[&str] = &[
    r#"var a = [1, [2, [3, [4, [5]]]], [], [[]], 'x']; [undefined, 0, 1, 2, 3, Infinity, -1, -Infinity, NaN, '2', null, true, 1.9, {valueOf: function () { return 2; }}].forEach(function (d) { t(function () { return a.flat(d); }); }); t(function () { return a.flat(); }); t(function () { return a.flat(Symbol('d')); }); print(q(a));"#,
    r#"t(function () { return [1, , 3, [4, , 6], , [, ]].flat(); }); t(function () { return [, [, [, ]]].flat(2); }); t(function () { return [[1, 2], {length: 1, 0: 'x'}, 'ab', null, undefined].flat(); }); t(function () { return A.flat.call({length: 3, 0: [1], 1: 'b', 2: [[2]]}); }); t(function () { return A.flat.call('abc'); }); t(function () { return A.flat.call(5); }); t(function () { return A.flat.call({length: 'x'}); }); (function () { t(function () { return 1; }); print(q([arguments].flat().length)); })(1, 2, 3);"#,
    r#"var o = spy({0: [1], 1: 'b', length: 2}); t(function () { return A.flat.call(o, {valueOf: function () { log.push('depth'); return 1; }}); }); said(); var a = spy([1, [2]], []); Object.defineProperty(a, 'constructor', {get: function () { log.push('constructor'); return undefined; }}); t(function () { return a.flat(); }); said(); t(function () { return a.flatMap(function (v) { log.push('call'); return [v, v]; }); }); said(); t(function () { return a.flatMap(5); }); said(); t(function () { return a.flat(Symbol('x')); }); said();"#,
    r#"t(function () { return [1, 2, 3].flatMap(function (v, i, all) { return [v * 2, i, all.length]; }); }); t(function () { return [1, 2].flatMap(function (v) { return [[v]]; }); }); t(function () { return [1, 2].flatMap(function (v) { return v; }); }); t(function () { return [1, , 2].flatMap(function (v) { return [, v]; }); }); t(function () { return [1, 2].flatMap(function () { return this.k; }, {k: [8]}); }); t(function () { return [1].flatMap(function () { 'use strict'; return typeof this; }); }); t(function () { return [1].flatMap(function () { return []; }); }); t(function () { return A.flatMap.call({length: 2, 0: 'p', 1: 'q'}, function (v) { return [v, v]; }); }); t(function () { return [1, 2, 3].flatMap(function (v) { if (v === 2) throw 'stop'; return v; }); });"#,
    r#"var a = [1, 2, 3, 4]; t(function () { return a.flatMap(function (v) { if (v === 1) { a.push(5); a.length = 3; a[1] = 'changed'; } return [v]; }); }); print(q(a)); var inner = [1, 2, 3]; var b = [0, inner, 9]; Object.defineProperty(inner, 0, {get: function () { inner.length = 2; b.length = 2; return 'got'; }}); t(function () { return b.flat(); }); var c = [[1, 2], [3]]; c[0][0] = c; t(function () { return c.flat(3).length; }); var deep = [1]; for (var i = 0; i < 60; i++) deep = [deep, i]; t(function () { return deep.flat(Infinity).length; });"#,
    r#"class L extends Array {} var l = new L(1, [2], 3); var f = l.flat(); print(f instanceof L, q(f)); f = l.flatMap(function (v) { return [v, v]; }); print(f instanceof L, f.length); var inner = L.of(5, 6); print(q([inner, [7]].flat()), [inner].flat() instanceof L); var a = [[1]]; a.constructor = {[Symbol.species]: function () { log.push('made ' + arguments.length + ' ' + arguments[0]); return {}; }}; t(function () { return a.flat(); }); t(function () { return a.flatMap(function () { return 3; }); }); said(); a.constructor = {[Symbol.species]: function () { return Object.freeze([]); }}; t(function () { return a.flat(); }); t(function () { return a.flatMap(function () { return 3; }); });"#,
    r#"var c = []; c.push(c); t(function () { return c.flat(Infinity); }); t(function () { return c.flat(1e11); }); t(function () { return c.flat(500)[0] === c; }); c.push(1, c); t(function () { return c.flat(Infinity); }); t(function () { return c.flat(3).length; }); t(function () { return c.flatMap(function () { return c; }).length; }); var deep = [1, 2]; for (var i = 0; i < 1500; i++) deep = [deep]; t(function () { return deep.flat(Infinity); }); t(function () { var d = deep.flat(1499); return d; });"#,
];

const ARRAY_COPYING: &[&str] = &[
    // copyWithin
    r#"var ends = [undefined, 0, 1, 2, 4, 5, 9, -1, -2, -5, -9, NaN, Infinity, -Infinity, '1', 1.7]; ends.forEach(function (x) { t(function () { return [1, 2, 3, 4, 5].copyWithin(x); }, 'to ' + q(x)); t(function () { return [1, 2, 3, 4, 5].copyWithin(0, x); }, 'from ' + q(x)); t(function () { return [1, 2, 3, 4, 5].copyWithin(0, 1, x); }, 'end ' + q(x)); t(function () { return [1, 2, 3, 4, 5].copyWithin(2, 0, x); }, 'up ' + q(x)); });"#,
    r#"t(function () { return [1, , 3, , 5].copyWithin(0, 1); }); t(function () { return [1, , 3, , 5].copyWithin(2, 0, 3); }); t(function () { return [1, 2, 3].copyWithin(); }); var a = [1, 2]; print(a.copyWithin(0) === a); t(function () { return A.copyWithin.call({length: 4, 0: 'a', 3: 'd'}, 0, 2); }); t(function () { return A.copyWithin.call({length: 4, 0: 'a', 3: 'd'}, 1, 0, 3); }); t(function () { return typeof A.copyWithin.call(5, 0); });
var o = spy({0: 'a', 1: 'b', 2: 'c', length: 3}); function n(l, v) { return {valueOf: function () { log.push(l); return v; }}; } A.copyWithin.call(o, n('to', 1), n('from', 0), n('end', 2)); said(); var b = [1, 2, 3, 4]; b.copyWithin(0, {valueOf: function () { b.length = 2; return 1; }}); print(q(b));"#,
    // toReversed
    r#"t(function () { return [1, , 3].toReversed(); }); t(function () { return [].toReversed(); }); t(function () { return A.toReversed.call({length: 3, 0: 'a', 2: 'c'}); }); t(function () { return A.toReversed.call('abc'); }); t(function () { return A.toReversed.call(7); }); class L extends Array {} var l = L.of(1, 2); print(l.toReversed() instanceof L, l.toSorted() instanceof L, l.toSpliced(0, 1) instanceof L, l.with(0, 5) instanceof L, q(l)); var a = [1, 2]; print(a.toReversed() === a, q(a)); a.constructor = 5; t(function () { return a.toReversed(); }); t(function () { return a.toSorted(); }); t(function () { return a.toSpliced(0, 1, 9, 9); }); t(function () { return a.with(1, 9); }); A.toReversed.call(spy({0: 1, 1: 2, length: 2})); said();"#,
    // toSorted
    r#"t(function () { return [3, , 1, undefined, 2].toSorted(); }); t(function () { return [3, , 1, undefined, 2].toSorted(function (x, y) { return y - x; }); }); t(function () { return [10, 9, 1].toSorted(); }); t(function () { return A.toSorted.call({length: 3, 0: 'c', 2: 'a'}); }); t(function () { return A.toSorted.call('cab'); }); var a = [2, 1]; t(function () { return a.toSorted(function () { a.length = 0; a.push(7); return -1; }); }); print(q(a)); t(function () { return [1, 2].toSorted(null); }); t(function () { return A.toSorted.call(null, 5); }); t(function () { return A.toSorted.call(null); }); t(function () { return [2, 1].toSorted(function () { throw 'cmp'; }); }); A.toSorted.call(spy({0: 2, 1: 1, length: 2})); said(); t(function () { return A.toSorted.call({get length() { log.push('length'); return 0; }}, 5); }); said(); t(function () { return [1].toSorted(function () { print('called'); }); });"#,
    // toSpliced
    r#"var args = [[], [0], [1], [-1], [9], [-9], [undefined], [1, undefined], [1, 1], [0, 0, 'n'], [1, 1, 'n', 'm'], [1, 9, 'n'], [1, -1, 'n'], [3, 0, 'n'], [NaN, NaN], ['1', '1'], [Infinity, 1, 'n'], [-Infinity, Infinity], [1.9, 1.9, 'n']]; args.forEach(function (x) { t(function () { return A.toSpliced.apply([1, 2, 3], x); }, q(x)); t(function () { var a = [1, 2, 3]; var r = a.splice.apply(a, x); return [r, a]; }, 'splice ' + q(x)); });
t(function () { return [1, , 3, , 5].toSpliced(2, 1); }); t(function () { return A.toSpliced.call({length: 3, 0: 'a', 2: 'c'}, 0, 1, 'n'); }); t(function () { return A.toSpliced.call('abc', 1, 1); }); function n(l, v) { return {valueOf: function () { log.push(l); return v; }}; } A.toSpliced.call(spy({0: 'a', 1: 'b', 2: 'c', length: 3}), n('start', 1), n('skip', 1), 'x'); said();"#,
    // with
    r#"[0, 1, 2, 3, -1, -3, -4, NaN, undefined, null, '1', '7', 1.9, 2.5, 3.2, Infinity, -Infinity, -0, true, 1e21, 'x', {valueOf: function () { return 9; }}, {valueOf: function () { return 1; }}, [8], []].forEach(function (i) { t(function () { return [1, 2, 3].with(i, 'n'); }, q(i)); }); t(function () { return [1, , 3].with(0, 9); }); t(function () { return [1].with(0); }); t(function () { return [].with(0, 1); }); t(function () { return [1].with(Symbol('i'), 1); }); t(function () { return A.with.call({length: 2, 1: 'b'}, 0, 'n'); }); t(function () { return A.with.call('ab', 1, 'n'); }); A.with.call(spy({0: 1, 1: 2, length: 2}), {valueOf: function () { log.push('index'); return 1; }}, 'n'); said(); t(function () { return A.with.call(spy({0: 1, length: 1}), 5, 'n'); }); said(); var a = [1, 2, 3]; t(function () { return a.with({valueOf: function () { a.length = 1; return 0; }}, 'n'); });"#,
    // at, slice and concat ask the same way
    r#"[0, 1, 2, 3, -1, -3, -4, NaN, undefined, null, '1', 1.9, -0.5, Infinity, -Infinity, 1e21, {valueOf: function () { return 1; }}].forEach(function (i) { t(function () { return [[1, 2, 3].at(i), [1, 2, 3].slice(i), [1, 2, 3].slice(0, i), [1, 2, 3].indexOf(3, i), [1, 2, 3].lastIndexOf(1, i), [1, 2, 3].includes(3, i), [1, 2, 3].fill(0, i), [1, 2, 3].fill(0, 0, i)]; }, q(i)); });"#,
];

/// The wording and kind of each error. Values whose text this engine cannot tell are left out.
const ARRAY_MESSAGES: &[&str] = &[
    r#"Object.getOwnPropertyNames(A).forEach(function (n) { if (n === 'length' || n === 'constructor') return; t(function () { return A[n].call(null, function () {}); }, n); t(function () { return A[n].call(undefined, 5); }, n); t(function () { 'use strict'; var f = A[n]; return f(); }, n); });"#,
    r#"['forEach', 'filter', 'map', 'every', 'some', 'find', 'findIndex', 'findLast', 'findLastIndex', 'reduce', 'reduceRight', 'flatMap'].forEach(function (n) { [undefined, null, 5, -0, NaN, 'abc', '', true, {}, [1, 2], Symbol('q')].forEach(function (v, i) { t(function () { return [1, 2][n](v); }, n + ' ' + i); }); t(function () { return [][n](); }, n); });"#,
    r#"[null, 5, -0, NaN, 'abc', '', true, {}, [1, 2], Symbol('q'), Math, Object.create(null), new TypeError('boo'), new Error(), new Error('m'), [], Object.prototype, A].forEach(function (v, i) { t(function () { return [1, 2].sort(v); }, 'sort ' + i); t(function () { return [1, 2].toSorted(v); }, 'toSorted ' + i); }); t(function () { return A.sort.call(null, 5); }); t(function () { return A.sort.call(null); });"#,
    r#"[[1, 2], {length: 2}, 'ab', [], {length: 0}].forEach(function (o, i) { ['reduce', 'reduceRight'].forEach(function (n) { t(function () { return A[n].call(o, function (a, b) { return a + b; }); }, n + i); }); }); t(function () { return [, , ,].reduce(function () {}); }); t(function () { return [, , ,].reduceRight(function () {}); }); t(function () { return [, , ,].reduce(function () {}, undefined); }); t(function () { return [].reduceRight(function () {}, 7); });"#,
    r#"t(function () { return new Array(-1); }); t(function () { return new Array(1.5); }); t(function () { return new Array(4294967296); }); t(function () { return new Array(NaN); }); t(function () { return Array(-0).length; }); t(function () { return new Array('3'); }); var M = 9007199254740991; t(function () { return A.push.call({length: M}, 1); }); t(function () { return A.push.call({length: M - 1}, 1, 2); }); t(function () { return A.push.call({length: M}); }); t(function () { return A.unshift.call({length: M}, 1); }); t(function () { return A.unshift.call({length: M}); }); t(function () { return A.unshift.call({length: M - 1}, 1, 2, 3); }); t(function () { return A.splice.call({length: M}, 0, 0, 1); }); t(function () { return A.toSpliced.call({length: M}, 0, 0, 1); }); t(function () { return A.toSpliced.call({length: 4294967295}, 0, 0, 1); }); t(function () { return A.toReversed.call({length: 4294967296}); }); t(function () { return A.toSorted.call({length: 4294967296}); }); t(function () { return A.with.call({length: 4294967296}, 0, 1); }); t(function () { return A.slice.call({length: 4294967296}); }); t(function () { return A.map.call({length: 4294967296}, function () {}); }); t(function () { return A.splice.call({length: 4294967296}, 0); }); t(function () { return [1].concat({length: M, [Symbol.isConcatSpreadable]: true}); });"#,
    r#"t(function () { return [Symbol('s')].join(); }); t(function () { return [1].join(Symbol('s')); }); t(function () { return [Object.create(null)].join(); }); t(function () { return [{toString: function () { return {}; }}].join(); }); t(function () { return '' + [Symbol('s')]; }); t(function () { return [Symbol('s'), 1].sort(); }); t(function () { return [2, 1].sort(function () { return Symbol('r'); }); }); t(function () { return [1, 2].fill(0, Symbol('s')); }); t(function () { return [1].at(Symbol('s')); }); t(function () { return [1].slice(0, Symbol('s')); }); t(function () { return [1].indexOf(1, Symbol('s')); }); t(function () { return [].indexOf(1, Symbol('s')); }); t(function () { return [].includes(1, Symbol('s')); }); t(function () { return [].lastIndexOf(1, Symbol('s')); }); t(function () { return [1].splice(0, Symbol('s')); }); t(function () { return A.map.call({length: Symbol('s')}, function () {}); });"#,
];

const ARRAY_SPECIES: &[&str] = &[
    r#"function made(c) { var a = [1, [2]]; a.constructor = c; return a; } var calls = {map: [function (x) { return x; }], filter: [function () { return true; }], slice: [0], splice: [0, 2], concat: [3], flat: [], flatMap: [function (x) { return x; }]};
[undefined, null, 5, 'x', Symbol('c'), {}, {[Symbol.species]: undefined}, {[Symbol.species]: null}, {[Symbol.species]: 5}, {[Symbol.species]: {}}, {[Symbol.species]: () => 1}, {[Symbol.species]: [].map}, {[Symbol.species]: Array}, {[Symbol.species]: Object}, function () {}, Array, Object].forEach(function (c, i) { for (var n in calls) t(function () { var a = made(c); return a[n].apply(a, calls[n]); }, n + ' ' + i); });"#,
    r#"var calls = {map: [function (x) { return x; }], filter: [function (x) { return x !== 2; }], slice: [1], splice: [1, 1, 'n'], concat: [[4], 5], flat: [], flatMap: [function (x) { return [x, x]; }]}; for (var n in calls) { var a = [1, 2, 3]; a.constructor = {[Symbol.species]: function () { log.push('new ' + arguments.length + ' ' + arguments[0] + ' ' + (new.target !== undefined)); return spy({length: 0}, {}); }}; var r = a[n].apply(a, calls[n]); said(n); print(q(r), q(a)); log = []; }"#,
    r#"var calls = {map: [function (x) { return x; }], filter: [function () { return true; }], slice: [0], splice: [0, 2], concat: [3], flat: [], flatMap: [function (x) { return x; }]}; for (var n in calls) { [function () { return Object.freeze([]); }, function () { return Object.defineProperty([], 0, {value: 7}); }, function () { return Object.defineProperty([], 'length', {writable: false}); }, function () { return Object.freeze({length: 0}); }, function () { return [9, 9, 9, 9, 9]; }, function () { return {length: 9, 5: 'left'}; }, function () { throw 'no'; }].forEach(function (S, i) { var a = [1, 2]; a.constructor = {[Symbol.species]: S}; t(function () { return a[n].apply(a, calls[n]); }, n + ' ' + i); }); }"#,
    r#"class L extends Array { constructor() { super(...arguments); log.push('L ' + arguments.length); } } var l = new L(3, 1, 2); log = []; ['map', 'filter', 'flatMap'].forEach(function (n) { var r = l[n](function (x) { return x; }); print(n, r instanceof L, q(r)); }); said(); [l.slice(1), l.concat(4), l.flat(), l.splice(0, 1)].forEach(function (r) { print(r instanceof L, q(r)); }); said(); print(l.sort() === l, l.reverse() === l, q(l), l.length); class P extends Array {} Object.defineProperty(P, Symbol.species, {get: function () { return Array; }}); var p = P.of(1, 2); print(p instanceof P, p.map(function (x) { return x; }) instanceof P, p.slice() instanceof Array);"#,
    r#"var a = [1, 2, 3]; Object.defineProperty(a, 'constructor', {get: function () { log.push('constructor'); return {get [Symbol.species]() { log.push('species'); return undefined; }}; }}); a.map(function () { log.push('call'); }); said('map'); a.filter(function () { log.push('call'); }); said('filter'); a.slice({valueOf: function () { log.push('from'); return 0; }}, {valueOf: function () { log.push('to'); return 1; }}); said('slice'); a.splice({valueOf: function () { log.push('start'); return 0; }}, {valueOf: function () { log.push('count'); return 1; }}); said('splice'); a.concat([1]); said('concat'); t(function () { return a.map(5); }); said('map 5'); a.toReversed(); a.toSorted(); a.with(0, 1); a.toSpliced(0, 1); a.sort(); a.reverse(); a.fill(1); a.forEach(function () {}); said('none');"#,
    r#"A.constructor = {[Symbol.species]: function (n) { this.n = n; }}; t(function () { return [1, 2].map(function (x) { return x; }); }); A.constructor = undefined; t(function () { return [1, 2].map(function (x) { return x; }); }); delete A.constructor; t(function () { return [1, 2].slice(1); }); A.constructor = Array; Object.defineProperty(Array, Symbol.species, {value: function () { this.other = 1; }}); t(function () { return [1].slice(); }); t(function () { return [1].concat(2); }); t(function () { return [1].toReversed(); }); delete Array[Symbol.species]; t(function () { return [1].slice(); }); Object.defineProperty(Array, Symbol.species, {value: null}); t(function () { return [1].filter(function () { return true; }); });"#,
    r#"var o = {length: 2, 0: 'a', 1: 'b', constructor: function () { print('not asked'); }}; ['map', 'filter', 'flatMap'].forEach(function (n) { t(function () { return A[n].call(o, function (x) { return x; }); }, n); }); t(function () { return A.slice.call(o); }); t(function () { return A.concat.call(o, 1).length; }); t(function () { return A.splice.call(o, 0, 1); }); print(q(o.length));"#,
    r#"var s = Symbol.isConcatSpreadable; t(function () { return [1].concat({length: 2, 0: 'a', [s]: true}, 'b'); }); var no = [2, 3]; no[s] = false; t(function () { return [1].concat(no).length; }); no[s] = undefined; t(function () { return [1].concat(no); }); no[s] = 0; t(function () { return no.concat([5]).length; }); t(function () { return [].concat({length: '3', 1: 'x', [s]: 1}); }); t(function () { return [].concat({[s]: true}); }); t(function () { return [, 1].concat([, 2], [, ]); }); A[s] = false; t(function () { return [1].concat([2]).length; }); delete A[s]; Object.defineProperty(A, s, {get: function () { log.push('asked'); return undefined; }, configurable: true}); [1].concat([2], 3, {}); said();"#,
];

/// Which properties are read and written, and when: a getter and a setter on every element and on `length`.
const ARRAY_ORDER: &[&str] = &[
    r#"function n(l, v) { return {valueOf: function () { log.push(l); return v; }}; } var f = function (v, i) { log.push('call ' + i); return false; }, yes = function (v, i) { log.push('call ' + i); return true; };
var calls = {at: [n('i', 1)], fill: ['f', n('from', 0), n('to', 2)], find: [f], findIndex: [f], findLast: [f], findLastIndex: [f], lastIndexOf: ['z', n('from', 2)], pop: [], reverse: [], slice: [n('from', 0), n('to', 2)], includes: ['z', n('from', 0)], indexOf: ['z', n('from', 1)], join: ['-'], forEach: [f], filter: [yes], map: [f], every: [yes], some: [f], reduce: [f], reduceRight: [f], shift: [], unshift: ['u'], splice: [n('start', 0), n('count', 1), 'n', 'm'], sort: [], copyWithin: [n('to', 0), n('from', 1)], push: ['p']};
for (var k in calls) { t(function () { return A[k].apply(spy({0: 'c', 1: 'a', 2: 'b', length: 3}), calls[k]) === undefined; }, k); said(); }"#,
    r#"var f = function () { return false; }; var calls = {pop: [], reverse: [], shift: [], unshift: ['u'], splice: [0, 2, 'n'], sort: [], copyWithin: [0, 1], push: ['p'], fill: ['f'], slice: [], map: [f], filter: [f], join: [], concat: [[7]], includes: ['q'], indexOf: ['q'], toReversed: [], toSorted: [], with: [0, 1], toSpliced: [0, 1]}; for (var k in calls) { var a = spy(['c', , 'a', 'b'], []); t(function () { return A[k].apply(a, calls[k]); }, k); said(); print(q(a)); log = []; }"#,
    r#"var o = {get length() { log.push('length'); return {valueOf: function () { log.push('valueOf'); return 0; }}; }}; ['at', 'fill', 'find', 'lastIndexOf', 'pop', 'reverse', 'slice', 'includes', 'indexOf', 'join', 'forEach', 'every', 'shift', 'unshift', 'splice', 'sort', 'push', 'flat', 'toReversed', 'toSorted', 'toSpliced', 'with', 'reduce'].forEach(function (n) { var from = {valueOf: function () { log.push('argument'); return 0; }}; t(function () { 'use strict'; return A[n].call(o, n === 'find' || n === 'forEach' || n === 'every' || n === 'reduce' ? function () {} : n === 'toSorted' || n === 'sort' ? undefined : from, from, from); }, n); said(); });"#,
    r#"var o = {length: 2, get 0() { throw 'at 0'; }, 1: 'b'}; ['at', 'fill', 'find', 'lastIndexOf', 'pop', 'reverse', 'slice', 'includes', 'indexOf', 'join', 'shift', 'splice', 'sort', 'flat', 'toReversed', 'toSorted', 'toSpliced', 'with', 'copyWithin'].forEach(function (n) { t(function () { return A[n].call(o, n === 'find' ? function () {} : n === 'toSorted' || n === 'sort' ? undefined : 0, 1); }, n); }); print(q(Object.keys(o)), o.length);"#,
    r#"['join', 'toString', 'toLocaleString'].forEach(function (n) { var o = {get length() { log.push('length'); return 1; }, get join() { log.push('join'); return function () { return 'joined ' + arguments.length; }; }, get 0() { log.push('0'); return {toString: function () { log.push('toString'); return 's'; }, toLocaleString: function () { log.push('toLocaleString'); return 'l'; }}; }}; t(function () { return A[n].call(o); }, n); said(); }); t(function () { return A.toString.call({join: 5}); }); t(function () { return A.toString.call(true); }); t(function () { return A.toString.call(function () {}); }); t(function () { return A.toString.call({join: function () { return this === undefined ? 1 : arguments; }}).length; });"#,
];

/// Holes, elements that come from a prototype, and elements that are accessors.
const ARRAY_HOLES: &[&str] = &[
    r#"function seen(n, a) { var s = []; var r = a[n](function (v, i, x) { if (n === 'reduce' || n === 'reduceRight') { s.push(q(i) + '@' + x); return v; } s.push(q(v) + '@' + i); return n === 'every'; }); return [s.join(' '), r]; } ['forEach', 'filter', 'map', 'every', 'some', 'find', 'findIndex', 'findLast', 'findLastIndex', 'reduce', 'reduceRight', 'flatMap'].forEach(function (n) { t(function () { return seen(n, [, 1, , undefined, 3, , ]); }, n); });"#,
    r#"var a = [, 1, , undefined, 3, , ]; t(function () { return [a.indexOf(undefined), a.lastIndexOf(undefined), a.includes(undefined), [, ].includes(undefined), [, ].indexOf(undefined), a.at(0), a.at(-1), a.join('/'), a.slice(1, 4), a.concat([, 5]), a.toReversed(), a.toSorted(), a.with(0, 9), a.toSpliced(1, 1), a.flat()]; }); ['reverse', 'sort', 'shift', 'pop'].forEach(function (n) { t(function () { var b = a.slice(); var r = b[n](); return [r === b ? 'itself' : r, b]; }, n); }); t(function () { var b = a.slice(); return [b.splice(1, 2, 'n'), b, b.unshift('u'), b, b.fill('f', 1, 3), b.copyWithin(0, 3)]; }); t(function () { return [...a, ...a.keys()]; }); t(function () { return new Array(3).map(function () { return 1; }); }); t(function () { return new Array(3).fill().map(function (v, i) { return i; }); });"#,
    r#"A[1] = 'proto'; A[3] = 'far'; var f = function (v) { return v; }; t(function () { var a = [0, , 2]; return [a.indexOf('proto'), a.includes('proto'), a.lastIndexOf('proto'), a.join(), a.slice(), a.map(f), a.filter(f), a.concat([5, , 6]), a.flat(), a.flatMap(f), a.toReversed(), a.toSorted(), a.with(0, 'w'), a.toSpliced(0, 1), a.at(1), a.reduce(function (x, y) { return x + '+' + y; }), a.findLast(f), a.every(f)]; }); ['reverse', 'sort', 'shift', 'pop'].forEach(function (n) { var b = [0, , 2]; b[n](); print(n, q(b), Object.keys(b).join()); }); var c = [0, , 2]; print(q(c.splice(0, 2)), q(c), Object.keys(c).join()); c = [0, , 2]; c.unshift('u'); print(q(c), Object.keys(c).join()); c = [0, , 2]; c.copyWithin(0, 1); print(q(c), Object.keys(c).join()); c = [0, 1, 2]; c.push('p'); print(q(c), Object.keys(c).join()); delete A[1]; delete A[3];"#,
    r#"Object.prototype[1] = 'from Object'; var a = [0, , 2]; t(function () { return [a.indexOf('from Object'), a.join(), a.slice(), a.concat(), a.map(function (v) { return v; }), A.slice.call({length: 3})]; }); a.reverse(); print(Object.keys(a).join()); a.sort(); print(Object.keys(a).join(), q(a)); delete Object.prototype[1]; var p = Object.create(A); p[0] = 'mine'; var b = [, 'x']; Object.setPrototypeOf(b, p); t(function () { return [b.slice(), b.indexOf('mine'), b.join(), b.shift(), b.length, b.concat([1])]; }); print(q(b), Object.keys(b).join());"#,
    r#"var text = ''; function add(s) { text += s + ' '; } function tell(l) { print(l, text); text = ''; } Object.defineProperty(A, 1, {get: function () { add('get on ' + (this === a)); return 'got'; }, set: function (v) { add('set ' + q(v)); }, configurable: true}); var a = [0, , 2]; t(function () { return [a.join(), a.slice(), a.indexOf('got'), a.map(function (v) { return v; })]; }); tell('reads'); a.reverse(); tell('reverse'); print(Object.keys(a).join()); a = [0]; a.push('p'); tell('push'); print(a.length, Object.keys(a).join()); a = [0, , 2]; a.sort(); tell('sort'); a = [5]; a.unshift('u'); tell('unshift'); print(a.length, Object.keys(a).join()); a = [1, 2, 3]; a.splice(1, 1); tell('splice'); print(q(Object.keys(a))); a = []; a[2] = 'far'; a.fill('f'); tell('fill'); a = [1, , 3]; a.pop(); a.pop(); tell('pop'); t(function () { a = [7, 8, 9].map(function (v) { return v; }); return Object.keys(a); }); tell('map'); t(function () { return Object.keys([7, 8].concat([9])); }); tell('concat'); delete A[1];"#,
    r#"Object.defineProperty(A, 0, {value: 'fixed', writable: false, configurable: true}); t(function () { var a = []; a.push(1); return a; }, 'push'); t(function () { var a = [, 2]; a.reverse(); return a; }, 'reverse'); t(function () { return [, 5].fill(1); }, 'fill'); t(function () { return [3, 4].map(function (v) { return v; }); }, 'map'); t(function () { return [3, 4].slice(); }, 'slice'); t(function () { var a = []; a.unshift(1); return a; }, 'unshift'); t(function () { return Array.of(1); }, 'of'); t(function () { return Array.from([1]); }, 'from'); t(function () { var a = [, 1]; a.sort(); return a; }, 'sort'); t(function () { var a = [1]; a.push(2); a.shift(); return a; }, 'shift'); delete A[0];"#,
    r#"function g(n, more) { var a = [5, 6, 7]; Object.defineProperty(a, 1, {get: function () { log.push('get'); if (more) more(a); return 'g'; }, set: function (v) { log.push('set ' + q(v)); }, enumerable: true, configurable: true}); t(function () { return A[n].apply(a, n === 'splice' || n === 'toSpliced' ? [0, 1] : n === 'push' || n === 'unshift' || n === 'fill' ? ['n'] : n === 'map' || n === 'filter' ? [function (v) { return v; }] : []); }, n); said(); print(a.length, Object.keys(a).join()); log = []; }
['slice', 'concat', 'join', 'reverse', 'sort', 'shift', 'pop', 'splice', 'unshift', 'push', 'fill', 'map', 'filter', 'toReversed', 'toSorted', 'toSpliced', 'flat'].forEach(function (n) { g(n); g(n, function (a) { a.length = 2; }); g(n, function (a) { a.push('more'); }); });"#,
];

/// Lengths past an array's, up to `2^53 - 1`, and kinds of object other than arrays.
const ARRAY_LARGE: &[&str] = &[
    r#"var M = 9007199254740991; function big() { var o = {length: M}; o[M - 1] = 'y'; o[M - 2] = 'x'; o[M - 4] = 'w'; return o; } var is = function (v) { return v === 'x'; };
t(function () { var o = big(); return [A.at.call(o, -1), A.at.call(o, M - 2), A.lastIndexOf.call(o, 'x'), A.lastIndexOf.call(o, 'y', -2 - M), A.findLast.call(o, is), A.findLastIndex.call(o, is), A.includes.call(o, 'y', -3), A.includes.call(o, undefined, -3), A.indexOf.call(o, 'y', -3), A.indexOf.call(o, 'y', Infinity)]; });
t(function () { return A.slice.call(big(), -5); }); t(function () { return A.slice.call(big(), M - 3, M); }); t(function () { var o = big(); A.fill.call(o, 'f', -2); return o; }); t(function () { var o = big(); return [A.pop.call(o), o]; }); t(function () { var o = big(); A.copyWithin.call(o, -4, -2); return o; }); t(function () { var o = big(); return [A.splice.call(o, -2, 1, 'n'), o]; }); t(function () { var o = big(); return [A.splice.call(o, -2, 2), o]; }); t(function () { var o = big(); return [A.splice.call(o, -1, 0), o]; });"#,
    r#"t(function () { return A.at.call({length: Infinity, 9007199254740990: 'z'}, -1); }); t(function () { var o = {length: 4294967295}; return [A.push.call(o, 'a', 'b'), o]; }); t(function () { var o = {length: 4294967296, 4294967295: 'e'}; return [A.pop.call(o), o]; }); t(function () { var o = {length: 4294967297, 4294967294: 'a', 4294967295: 'b', 4294967296: 'c'}; return [A.indexOf.call(o, 'c', -3), A.slice.call(o, -3), A.lastIndexOf.call(o, 'a'), A.splice.call(o, -3, 1), o]; }); t(function () { var o = {length: 9007199254740989}; return [A.push.call(o, 1, 2), o]; }); t(function () { var a = []; a.length = 4294967295; try { a.push('x', 'y'); } catch (e) { print(e.name, a.length, a[4294967295], a[4294967296]); } return a.length; }); t(function () { var a = []; a.length = 4294967294; a.push('last'); return [a.length, a[4294967294], a.pop(), a.length]; }); t(function () { var a = []; a.length = 4294967295; return a.unshift(); });"#,
    r#"t(function () { return A.push.call({length: 9007199254740991 + 10}); }); t(function () { var o = {length: 9007199254740990}; A.push.call(o, 'last'); return o; }); t(function () { var a = [1]; a.length = 4294967295; return [a.at(-1), a.indexOf(1), a.slice(-2).length, a.lastIndexOf(1, 5), a.includes(undefined), a.find(function () { return true; })]; });"#,
    r#"['at', 'concat', 'includes', 'indexOf', 'lastIndexOf', 'join', 'slice', 'flat', 'toReversed', 'toSorted', 'toSpliced', 'with', 'fill', 'copyWithin', 'reverse', 'sort', 'push', 'pop', 'shift', 'unshift', 'splice'].forEach(function (n) { [5, true, 'cab', Symbol('s'), {}, Math.max, {length: 2, 0: 'q'}].forEach(function (o, i) { t(function () { var r = A[n].apply(o, n === 'sort' || n === 'toSorted' ? [] : n === 'at' || n === 'splice' ? [0, 1] : [0]); return typeof r === 'object' && r !== null && !Array.isArray(r) ? typeof r + ' ' + r.length : typeof r === 'function' ? 'function' : r; }, n + ' ' + i); }); });"#,
    r#"(function (a, b, c) { t(function () { return 0; }); print(q(A.slice.call(arguments, 1)), q(A.map.call(arguments, function (v) { return v + 1; })), A.join.call(arguments, '-'), A.indexOf.call(arguments, 3), A.pop.call(arguments), arguments.length, A.shift.call(arguments), a, b, c); A.push.call(arguments, 'z'); print(arguments.length, a, b, c); A.reverse.call(arguments); print(a, b, c); A.sort.call(arguments); print(a, b, c); A.fill.call(arguments, 0); print(a, b, c); })(1, 2, 3); (function (a, b) { 'use strict'; A.reverse.call(arguments); print(a, b, arguments[0], arguments[1]); })(1, 2);"#,
    r#"['forEach', 'filter', 'map', 'every', 'some', 'find', 'findIndex', 'findLast', 'findLastIndex', 'reduce', 'reduceRight', 'flatMap'].forEach(function (n) { ['ab', 7, {length: 2, 1: 'b'}, function (x, y) {}].forEach(function (o, i) { var s = []; t(function () { return [A[n].call(o, function (v, w, x, y) { s.push(q(typeof v === 'object' ? 'object' : v) + ',' + q(w) + ',' + typeof x + ',' + typeof y + ',' + arguments.length); return w; }, 'first'), s]; }, n + ' ' + i); }); });"#,
];

/// Targets that refuse a change: what is thrown, and what was done before.
const ARRAY_REFUSED: &[&str] = &[
    r#"var calls = {push: [1], pop: [], shift: [], unshift: [0], splice: [0, 1], reverse: [], sort: [], fill: [0], copyWithin: [0, 1]}; function each(l, make) { for (var n in calls) { var a = make(); t(function () { return A[n].apply(a, calls[n]) === a ? 'itself' : 'other'; }, l + ' ' + n); print(q(a), a.length); } }
each('frozen', function () { return Object.freeze([3, 1, 2]); }); each('sealed', function () { return Object.seal([3, 1, 2]); }); each('not extensible', function () { return Object.preventExtensions([3, , 2]); }); each('length', function () { return Object.defineProperty([3, , 2], 'length', {writable: false}); });"#,
    r#"var calls = {push: [1], pop: [], shift: [], unshift: [0], splice: [0, 1], splice2: [1, 0, 'a', 'b'], reverse: [], sort: [], fill: [0], copyWithin: [0, 1]}; function each(l, make) { for (var n in calls) { var a = make(); t(function () { return A[n === 'splice2' ? 'splice' : n].apply(a, calls[n]) === a ? 'itself' : 'other'; }, l + ' ' + n); print(q(a), a.length); } }
each('frozen object', function () { return Object.freeze({length: 3, 0: 3, 1: 1, 2: 2}); }); each('sealed object', function () { return Object.seal({length: 3, 0: 3, 1: 1, 2: 2}); }); each('object', function () { return Object.preventExtensions({length: 3, 0: 3, 2: 2}); }); each('no length', function () { return Object.preventExtensions({0: 1}); }); each('one fixed', function () { return Object.defineProperty([3, 1, 2], 1, {value: 'fixed', writable: false, configurable: false, enumerable: true}); }); each('one read-only', function () { return Object.defineProperty([3, 1, 2], 1, {value: 'fixed', writable: false}); }); each('one kept', function () { return Object.defineProperty([3, 1, 2], 2, {configurable: false}); }); each('getter only', function () { return Object.defineProperty([3, 1, 2], 1, {get: function () { return 'g'; }}); });"#,
    r#"[5, 'ab', true].forEach(function (o, i) { var calls = {push: [1], pop: [], shift: [], unshift: [0], splice: [0, 1], reverse: [], sort: [], fill: [0], copyWithin: [0, 1]}; for (var n in calls) t(function () { var r = A[n].apply(o, calls[n]); return typeof r; }, i + ' ' + n); }); t(function () { return A.push.call(Math.max, 1); }); t(function () { return A.pop.call(Math.max); }); try { A.push.call(function (a) {}, 1); } catch (e) { print(e.name); } t(function () { return A.push.call({get length() { return 0; }}, 1); }); t(function () { return A.push.call({length: 0, set length(v) { throw 'set ' + v; }}, 1); }); t(function () { return A.pop.call(Object.defineProperty({}, 'length', {value: 0})); }); t(function () { return A.shift.call(Object.defineProperty({}, 'length', {value: 0})); });
t(function () { return A.push.call(Object.freeze([]), 1); }); t(function () { return A.push.call(Object.freeze([])); }); t(function () { return A.pop.call(Object.freeze([])); }); t(function () { return A.unshift.call(Object.freeze([])); }); t(function () { return A.splice.call(Object.freeze([]), 0, 0); }); t(function () { return A.reverse.call(Object.freeze([1])).length; }); t(function () { return A.sort.call(Object.freeze([1])).length; }); t(function () { return A.sort.call(Object.freeze([1, 2])).length; }); t(function () { return A.fill.call(Object.freeze([1]), 1, 1).length; });"#,
    // The one that has the property is not the one that is written to.
    r#"function on(proto, l) { var o = {__proto__: proto}; Object.defineProperty(o, 'length', {value: l, writable: true}); return o; } var got = Object.defineProperty([], 1, {get: function () { return 'g'; }, configurable: true}), fixed = Object.defineProperty([], 1, {value: 5}); t(function () { return A.fill.call(on(got, 2), 1, 1); }); t(function () { return A.fill.call(on(fixed, 2), 1, 1); }); var n = Object.create(null); n.length = 2; Object.defineProperty(n, 1, {get: function () {}}); t(function () { return A.fill.call(n, 1); }); n = Object.freeze(Object.create(null)); t(function () { return A.push.call(n, 1); });
t(function () { return A.pop.call(new String('')); }); t(function () { return A.push.call(new String('ab'), 1); }); t(function () { return A.reverse.call('abc'); }); t(function () { return A.reverse.call('a').length; });"#,
    r#"function sp(make) { var a = [1, 2]; a.constructor = {[Symbol.species]: make}; return a; } function kept() { return Object.defineProperty([9, 9, 9, 9, 9, 9], 4, {value: 'kept', configurable: false}); }
t(function () { return sp(kept).slice(); }); t(function () { return sp(function () { return Object.preventExtensions(kept()); }).concat([3]); }); t(function () { return sp(function () { return Object.freeze([9, 9, 9]); }).slice(); }); t(function () { return sp(function () { return new String('abc'); }).map(function (v) { return v; }); }); t(function () { return sp(function () { return Object.preventExtensions([9]); }).slice(); }); t(function () { return sp(function () { return Object.preventExtensions(Object.defineProperty([9], 'length', {writable: false})); }).slice(); });"#,
    // Objects made by a class of the program are named after it.
    r#"function K() { this.length = 1; this[0] = 1; } class C { get length() { return 0; } } t(function () { return A.pop.call(Object.freeze(new K())); }); t(function () { return A.fill.call(Object.freeze(new K()), 2); }); t(function () { return A.push.call(Object.freeze(new K()), 2); }); t(function () { return A.push.call(new C()); }); t(function () { return [1].sort(new K()); }); t(function () { return [1].toSorted(new C()); }); t(function () { return [].with({valueOf: function () { return 3; }, constructor: K}, 1); }); class L extends Array {} t(function () { return A.pop.call(Object.freeze(L.of(1))); });"#,
];

/// Callbacks and conversions that change the array while a method is at work on it.
const ARRAY_CHANGED: &[&str] = &[
    r#"var changes = {grow: function (a) { a.push('n1', 'n2'); }, cut: function (a) { a.length = 2; }, empty: function (a) { a.length = 0; }, hole: function (a) { delete a[2]; }, write: function (a) { a[2] = 'changed'; }, getter: function (a) { Object.defineProperty(a, 2, {get: function () { return 'got'; }, configurable: true}); }, freeze: function (a) { Object.freeze(a); }, proto: function (a) { delete a[2]; A[2] = 'inherited'; }, far: function (a) { a[100] = 'far'; }, shift: function (a) { a.shift(); }, sort: function (a) { a.sort(function (x, y) { return y - x; }); }, other: function (a) { Object.setPrototypeOf(a, null); }};
['forEach', 'map', 'filter', 'some', 'every', 'find', 'findIndex', 'findLast', 'findLastIndex', 'reduce', 'reduceRight', 'flatMap'].forEach(function (n) { for (var c in changes) { var a = [1, 2, 3, 4], s = [], first = true; var r = A[n].call(a, function (v, w) { s.push(n === 'reduce' || n === 'reduceRight' ? w : v); if (first) { first = false; changes[c](a); } return n === 'every' ? true : n === 'map' ? s.length : n === 'filter'; }, 0); delete A[2]; print(n, c, q(s), q(r), a.length); } });"#,
    r#"var changes = {grow: function (a) { a.push('n1', 'n2'); }, cut: function (a) { a.length = 1; }, empty: function (a) { a.length = 0; }, write: function (a) { a[1] = 'changed'; }, hole: function (a) { delete a[1]; }}; ['indexOf', 'includes', 'lastIndexOf', 'slice', 'splice', 'fill', 'at', 'copyWithin', 'with', 'toSpliced', 'flat'].forEach(function (n) { for (var c in changes) { var a = [1, 2, 3, 4]; var arg = {valueOf: function () { changes[c](a); return n === 'lastIndexOf' ? 3 : 0; }}; t(function () { var r = n === 'fill' || n === 'indexOf' || n === 'includes' || n === 'lastIndexOf' ? a[n](n === 'fill' ? 'f' : undefined, arg) : n === 'slice' || n === 'at' || n === 'flat' ? a[n](arg) : a[n](arg, 2); return r === a ? 'itself' : r; }, n + ' ' + c); print(q(a)); } });"#,
    r#"var changes = {grow: function (a) { a.push('n1'); }, cut: function (a) { a.length = 1; }, write: function (a) { a[2] = 'changed'; }, hole: function (a) { delete a[2]; }, freeze: function (a) { Object.freeze(a); }}; for (var c in changes) { var a = [{toString: function () { changes[c](a); return 'z'; }}, 'b', 'a']; t(function () { return a.join(); }, 'join ' + c); a = [{toString: function () { changes[c](a); return 'z'; }}, 'b', 'a']; t(function () { return a.sort().length; }, 'sort ' + c); print(a.length, Object.keys(a).join(), a[1], a[2]); a = [3, 2, 1]; var once = true; t(function () { return a.sort(function (x, y) { if (once) { once = false; changes[c](a); } return x - y; }); }, 'compare ' + c); print(q(a)); a = [3, 2, 1]; once = true; t(function () { return a.toSorted(function (x, y) { if (once) { once = false; changes[c](a); } return x - y; }); }, 'toSorted ' + c); }"#,
    r#"var a = [1, 2, 3]; a.constructor = {[Symbol.species]: function () { a.length = 1; return []; }}; t(function () { return a.map(function (v) { return v; }); }); print(q(a)); a = [1, 2, 3]; a.constructor = {[Symbol.species]: function () { a.push(4); return []; }}; t(function () { return a.slice(1); }); print(q(a)); a = [1, 2, 3]; a.constructor = {[Symbol.species]: function () { a.length = 0; return []; }}; t(function () { return a.splice(0, 2, 'n'); }); print(q(a)); a = [1, 2, 3]; a.constructor = {[Symbol.species]: function () { return a; }}; t(function () { return a.slice(1); }); a = [1, 2, 3]; a.constructor = {[Symbol.species]: function () { return a; }}; t(function () { return a.concat(['n']); }); a = [1, 2, 3, 4]; a.constructor = {[Symbol.species]: function () { return a; }}; t(function () { return a.filter(function (v) { return v % 2 === 0; }); }); print(q(a)); a = [1, 2, 3, 4]; a.constructor = {[Symbol.species]: function () { return a; }}; t(function () { return a.splice(1, 2, 'x'); }); print(q(a));"#,
    r#"var a = [1, 2]; a.push(a); t(function () { return a.join(); }); t(function () { return [a, a].join(';'); }); var b = [3]; a[2] = b; b.push(a, 4); t(function () { return a.join() + '|' + b.join(); }); var c = [{toString: function () { return c.join('+'); }}, 1]; t(function () { return c.join(); }); var d = [{toString: function () { throw 'stop'; }}]; t(function () { return d.join(); }); t(function () { return d.join(); }); d[0] = 'fine'; t(function () { return d.join(); }); var e = [1]; e.push(e); t(function () { return e.toLocaleString; }, 'fn'); var o = {length: 2, 0: 'x'}; o[1] = {toString: function () { return A.join.call(o); }}; t(function () { return A.join.call(o); });"#,
];

/// `toLocaleString` where no number or date is in the array: those need the locale's own rules, which are not built.
const ARRAY_LOCALE: &[&str] = &[
    r#"var o = {toLocaleString: function () { return arguments.length + '/' + A.join.call(arguments, ';') + '/' + (this === o); }}; t(function () { return [o, o].toLocaleString(); }); t(function () { return [o].toLocaleString('de'); }); t(function () { return [o].toLocaleString('de', 7); }); t(function () { return [o].toLocaleString(undefined, 5); }); t(function () { return [o].toLocaleString(null); }); t(function () { return [o].toLocaleString(1, 2, 3); }); t(function () { return [null, undefined, , true, o, [o, [false]]].toLocaleString('x'); }); t(function () { return [].toLocaleString(); }); t(function () { return [null].toLocaleString(); }); t(function () { return A.toLocaleString.call({length: 2, 1: o}); });"#,
    r#"function L(r) { return {toLocaleString: function () { return r; }}; } t(function () { return [L(5), L(null), L(undefined), L(true), L({toString: function () { return 'str'; }})].toLocaleString(); }); t(function () { return [L(Symbol('r'))].toLocaleString(); }); t(function () { return [{toLocaleString: 5}].toLocaleString(); }); t(function () { return [{toLocaleString: null}].toLocaleString(); }); t(function () { return [{toLocaleString: 'x'}].toLocaleString(); }); t(function () { return [{toLocaleString: {}}].toLocaleString(); }); t(function () { return [Object.create(null)].toLocaleString(); }); t(function () { return [{}, {toString: function () { return 'own'; }}].toLocaleString(); }); t(function () { return [L('a'), {toLocaleString: function () { throw 'stop'; }}, L('b')].toLocaleString(); }); t(function () { return [Symbol('d')].toLocaleString(); });"#,
    r#"var a = [true]; a.push(a, false); t(function () { return a.toLocaleString(); }); t(function () { return a.join(); }); var o = {toLocaleString: function () { return a.join('+'); }}; a = [true, o]; t(function () { return a.toLocaleString(); }); o.toString = function () { return a.toLocaleString(); }; t(function () { return a.join('-'); }); Boolean.prototype.toLocaleString = function () { 'use strict'; return typeof this + arguments.length; }; t(function () { return [true, false].toLocaleString(); }); A.toLocaleString.call(spy({0: true, 1: null, length: 2})); said(); a = [{toLocaleString: function () { a.length = 1; a.push(false); return 'cut'; }}, true, true]; t(function () { return a.toLocaleString(); });"#,
    r#"t(function () { return ['x', 'y', ''].toLocaleString(); }); t(function () { return ['x', ['y', true]].toLocaleString('de', {}); }); t(function () { return A.toLocaleString.call('ab'); }); t(function () { return A.toLocaleString.call(5); }); String.prototype.toLocaleString = function () { 'use strict'; return typeof this + ' ' + this + ' ' + arguments.length; }; t(function () { return ['x', new String('y')].toLocaleString(); });"#,
];

const ARRAY_SORTING: &[&str] = &[
    r#"[['b', 'a', 'c'], [3, 20, 100, 1], [true, false, null, 'x', undefined, 1], ['a', 'B', 'aa', '', 'A'], ['\u00e9', 'z', '\ud83d\ude00', '\uffff', '\ud800'], [-1, -2, 5, 0, -0, 1.5, 1e21, NaN, Infinity], [[2], [1, 5], [1]], [{}, 'p', 'n'], ['10', 9, '9', 10], [undefined, undefined, 1], [, , 3, undefined, 1]].forEach(function (a) { print(q(a.slice().sort().map(function (v) { return typeof v === 'string' ? v.length : v; }))); print(q(a.toSorted() .map(function (v) { return typeof v === 'string' ? v.length : v; })), q(a.slice().sort(function () { return 0; }).length)); });"#,
    r#"function pairs(n, cmp) { var s = [], a = []; for (var i = 0; i < n; i++) a.push((i * 7919 + 13) % (n + 3)); a.sort(function (x, y) { s.push(x + ':' + y); return cmp(x, y); }); return s.length + ' ' + s.slice(0, 12).join(' ') + ' | ' + a.slice(0, 30).join(); } [1, 2, 3, 5, 8, 9, 17, 33, 64, 70, 130].forEach(function (n) { print(n, pairs(n, function (x, y) { return x - y; })); print(n, pairs(n, function (x, y) { return y - x; })); print(n, pairs(n, function (x, y) { return x > y; })); });"#,
    r#"[function () { return NaN; }, function () { return undefined; }, function () { return '-1'; }, function () { return -0.5; }, function () { return -Infinity; }, function () { return {valueOf: function () { return -1; }}; }, function () { return true; }, function () { return null; }, function (x, y) { return x < y ? -1 : 1; }, function () { return this === undefined ? -1 : 1; }, function () { 'use strict'; return this === undefined ? -1 : 1; }, function () { return arguments.length - 3; }].forEach(function (f, i) { t(function () { return [1, 5, 3, 2, 4].sort(f); }, i); t(function () { return [1, 5, 3, 2, 4].toSorted(f); }, i); });"#,
    r#"var a = [3, undefined, 1, , 2]; t(function () { return a.sort(function (x, y) { if (x === undefined || y === undefined) print('undefined compared'); return x - y; }); }); a = [3, 2, 1, 4]; t(function () { return a.sort(function (x, y) { if (y === 1 || x === 1) throw 'stop'; return x - y; }); }); print(q(a)); var o = spy({0: 3, 1: 2, 2: 1, length: 3}); t(function () { return A.sort.call(o, function () { throw 'stop'; }); }); said(); t(function () { return A.sort.call(o, function (x, y) { log.push('?'); return x - y; }) === o; }); said(); var h = {length: 4, 0: 'b', 3: 'a'}; A.sort.call(h); print(q(h)); h = {length: 4, 3: undefined, 1: 'x'}; A.sort.call(h); print(q(h));"#,
    r#"var people = []; for (var i = 0; i < 60; i++) people.push({age: (i * 37) % 7, n: i}); people.sort(function (x, y) { return x.age - y.age; }); print(people.map(function (p) { return p.age + '.' + p.n; }).join(' ')); var words = 'the quick brown fox jumps over the lazy dog again and again until the end of the day'; var list = [], w = ''; for (var j = 0; j < words.length; j++) { if (words[j] === ' ') { list.push(w); w = ''; } else w += words[j]; } print(list.sort().join(' ')); print(list.sort(function (x, y) { return x.length - y.length; }).join(' ')); var calls = 0; [2, 1].sort({valueOf: 1}.nope); var c = [{toString: function () { calls++; return 'b'; }}, {toString: function () { calls++; return 'a'; }}, {toString: function () { calls++; return 'c'; }}]; c.sort(); print(calls);"#,
    // `toSorted` asks for other pairs than `sort` does below eight elements.
    r#"function pairs(n, cmp, sorted) { var s = 0, first = [], a = []; for (var i = 0; i < n; i++) a.push((i * 7919 + 13) % (n + 3)); function c(x, y) { s = (s * 31 + x * 7 + y) % 1000003; if (first.length < 24) first.push(x + ':' + y); return cmp(x, y); } a = sorted ? a.toSorted(c) : a.sort(c); return s + ' ' + first.join(' ') + ' | ' + a.slice(0, 20).join(); }
[2, 3, 4, 5, 6, 7, 8, 9, 17, 33, 63, 64, 65, 130, 300].forEach(function (n) { [function (x, y) { return x - y; }, function (x, y) { return y - x; }, function (x, y) { return x > y; }, function () { return -1; }, function (x, y) { return (x * y) % 3 - 1; }].forEach(function (c, i) { print(n, i, pairs(n, c, true)); print(n, i, pairs(n, c, false)); }); });"#,
    r#"[[3, 1, 2], [1, 2, 3], [3, 2, 1], [2, 2, 1], [1, 3, 2, 4], [4, 3, 2, 1], [2, 1, 4, 3, 6, 5], [1, 2, 3, 0, 7, 6, 5]].forEach(function (a) { ['sort', 'toSorted'].forEach(function (n) { var s = []; a.slice()[n](function (x, y) { s.push(x + ':' + y); return x - y; }); print(n, a.join(), s.join(' ')); }); });
['sort', 'toSorted'].forEach(function (n) { [0, 1, 2].forEach(function (l) { A[n].call(spy({0: 'b', 1: 'a', length: l})); said(n + ' ' + l); }); }); var p = Object.create({0: 'x'}); p.length = 1; A.sort.call(p); print(Object.keys(p).join()); p.length = 2; A.sort.call(p); print(Object.keys(p).join());"#,
    r#"var mixed = [10, '1', '10', 9, 1, null, 'nul', 'nulls', true, 'tru\u00e9', 'true!', false, 1.5, '1.', '1.50', -1, '-', '', 1e21, '1e', NaN, 'NaM', 'NaO', Infinity, '\u0131', '\u00ff', '\ud83d', 0.1, '0.10', 1e-7]; function kinds(a) { return a.map(function (v) { return typeof v === 'string' ? '"' + escape(v) + '"' : String(v); }).join(' '); } print(kinds(mixed.slice().sort())); print(kinds(mixed.toSorted())); print(kinds(mixed.slice().reverse().sort())); for (var n = 2; n < 30; n += 3) print(n, kinds(mixed.slice(0, n).sort()), kinds(mixed.slice(n).toSorted())); var many = []; for (var i = 0; i < 200; i++) many.push(i % 3 ? i * 37 % 101 : '' + i * 53 % 97); print(kinds(many.sort()));"#,
];

/// One program for many: the seed is the last line, and the steps are drawn from it by the program itself, so Chrome
/// runs the very same text. It makes arrays of several kinds, calls method after method on them, some with callbacks
/// that change the array, and prints each answer and what became of the array.
const RANDOM: &str = r#"
function go(seed, steps) { var x = seed * 7919 + 1; function below(n) { x = (x * 48271) % 2147483647; return x % n; } function pick(l) { return l[below(l.length)]; }
var things = [0, 1, 2, 3, -1, 1.5, -0, NaN, 'a', 'b', '10', '', true, null, undefined, 7, 100]; function value() { return below(6) ? pick(things) : below(2) ? [pick(things), pick(things)] : [[pick(things)], , 1]; } function many(n) { var l = []; while (n-- > 0) l.push(value()); return l; } function at() { return pick([0, 1, 2, 3, -1, -2, 5, undefined, 9, -9]); }
function make() { var a, i, n = below(8); switch (below(9)) { case 0: a = []; for (i = 0; i < n; i++) a.push(below(20)); return a; case 1: a = many(n); if (n) delete a[below(n)]; return a; case 2: a = new Array(n); a[below(n + 1)] = value(); return a; case 3: a = {length: n}; for (i = 0; i < n; i++) if (below(4)) a[i] = value(); return a; case 4: a = many(n + 1); Object.defineProperty(a, below(n + 1), {get: function () { return 'got'; }, set: function () {}, enumerable: true, configurable: true}); return a; case 5: a = many(n); if (n) Object.defineProperty(a, below(n), {writable: false}); return a; case 6: return pick([Object.freeze, Object.seal, Object.preventExtensions])(many(n)); default: return many(n); } }
var a = make(); for (var s = 0; s < steps; s++) { if (below(6) === 0) a = make(); var turns = 0, change = below(5) ? 0 : 1 + below(6), when = below(3), act = function () { if (change && turns++ === when) switch (change) { case 1: a.length = 1; break; case 2: A.push.call(a, 'pushed'); break; case 3: delete a[1]; break; case 4: a[2] = 'written'; break; case 5: A[1] = 'inherited'; break; default: try { Object.defineProperty(a, 1, {get: function () { return 'late'; }, configurable: true}); } catch (x0) {} } };
var truth = below(4), f = function (v, i) { act(); return truth === 0 ? v : truth === 1 ? i % 2 === 0 : truth === 2 ? [v, i] : false; }, compare = function (p, r) { act(); return truth === 3 ? 0 : (truth ? 1 : -1) * ((p > r) - (p < r)); }, arg = below(5) ? at() : {valueOf: function () { act(); return 1; }};
var n = pick(['at', 'concat', 'copyWithin', 'fill', 'find', 'findIndex', 'findLast', 'findLastIndex', 'lastIndexOf', 'pop', 'push', 'reverse', 'shift', 'unshift', 'slice', 'sort', 'splice', 'includes', 'indexOf', 'join', 'forEach', 'filter', 'flat', 'flatMap', 'map', 'every', 'some', 'reduce', 'reduceRight', 'toReversed', 'toSorted', 'toSpliced', 'with', 'from', 'push', 'splice']), args;
switch (n) { case 'at': case 'flat': args = [arg]; break; case 'concat': args = [many(below(4)), value()]; break; case 'copyWithin': case 'slice': args = [arg, at(), at()]; break; case 'fill': case 'indexOf': case 'includes': args = [value(), arg]; break; case 'lastIndexOf': args = below(2) ? [value()] : [value(), arg]; break; case 'push': case 'unshift': args = many(below(4)); break; case 'splice': case 'toSpliced': args = [arg, at()].concat(many(below(4))); break; case 'join': args = below(2) ? [] : ['-']; break; case 'sort': case 'toSorted': args = below(3) ? [compare] : []; break; case 'with': args = [arg, value()]; break; case 'pop': case 'shift': case 'reverse': case 'toReversed': args = []; break; case 'reduce': case 'reduceRight': args = below(2) ? [f] : [f, 'start']; break; default: args = [f]; }
var said; try { var r = n === 'from' ? Array.from(a, f) : A[n].apply(a, args); said = r === a ? 'itself' : q(r); } catch (e) { said = e instanceof Error ? e.name + ': ' + e.message : 'thrown ' + q(e); } delete A[1]; print(s, n, change, said); print(q(a), a.length, Object.keys(a).join()); if (a.length > 30) a = make(); } }
"#;

fn random_programs(seeds: std::ops::RangeInclusive<u32>) -> Vec<String> {
    seeds.map(|seed| format!("{SHOW}{RANDOM}go({seed}, 25);")).collect()
}

/// What reading elements from the row the store lends could get wrong: a hole where a prototype has the element, a row
/// that changed under a callback or a getter, elements past the row, and arrays longer than one look along it.
const ARRAY_LENT: &[&str] = &[
    r#"var a = [1, , 3, undefined, NaN, -0, 'x']; A[1] = 'up'; t(function () { return [a.indexOf('up'), a.lastIndexOf('up'), a.includes('up'), a.includes(undefined), a.indexOf(undefined), a.includes(NaN), a.indexOf(NaN), a.includes(0), a.indexOf(0), a.indexOf(-0)]; }); delete A[1]; t(function () { return [a.indexOf('up'), a.includes('up'), a.includes(undefined), a.indexOf(undefined), [, NaN].includes(undefined), [,].indexOf(undefined), [1, ,].includes(undefined)]; }); t(function () { return a.map(q); }); t(function () { return a.filter(function () { return true; }); });"#,
    r#"var a = []; for (var i = 0; i < 3000; i++) a.push(i % 1000); t(function () { return [a.indexOf(999), a.indexOf(999, 1000), a.indexOf(999, 2000), a.indexOf(-1), a.indexOf(0, 2001), a.includes(999, -1), a.includes(998, -1), a.includes('5')]; }); a[1023] = 'block'; a[1024] = 'next'; a[2047] = 'late'; a[2999] = 'end'; t(function () { return ['block', 'next', 'late', 'end'].map(function (v) { return [a.indexOf(v), a.includes(v), a.indexOf(v, 1024), a.indexOf(v, 1025), a.lastIndexOf(v)]; }); }); delete a[1024]; delete a[500]; t(function () { return [a.indexOf(undefined), a.includes(undefined), a.includes(undefined, 501), a.includes(undefined, 1025), a.indexOf('late'), a.indexOf('end', 1024)]; }); a.length = 5000; t(function () { return [a.indexOf('end'), a.includes(undefined, 1025), a.indexOf('gone'), a.lastIndexOf('end')]; });"#,
    r#"var a = [1, 2, , 4, 5], seen = ''; Object.defineProperty(A, 2, {get: function () { seen += this === a ? 'a' : '-'; a[3] = 'changed'; a.length = 4; return 'got'; }, configurable: true}); t(function () { return a.indexOf(4); }); t(function () { return [seen, a]; }); a = [1, 2, , 4, 5]; t(function () { return a.includes('changed'); }); a = [1, 2, , 4, 5]; t(function () { return a.includes(5); }); a = [1, 2, , 4, 5]; t(function () { return a.map(q); }); a = [1, 2, , 4, 5]; t(function () { return a.join(); }); a = [5, 2, , 4, 1]; t(function () { return a.slice(1); }); delete A[2]; print(seen);"#,
    r#"var act = {freeze: function (a) { Object.freeze(a); }, getter: function (a) { Object.defineProperty(a, 3, {get: function () { return 'late'; }, configurable: true}); }, hidden: function (a) { Object.defineProperty(a, 3, {value: 'hidden', enumerable: false}); }, shorter: function (a) { a.length = 2; }, longer: function (a) { a.push('p', 'q'); }, sparse: function (a) { a[100000] = 1; }, gone: function (a) { delete a[3]; }, other: function (a) { a[3] = 'written'; }, proto: function (a) { delete a[3]; Object.setPrototypeOf(a, {3: 'below'}); }}; Object.keys(act).forEach(function (n) { ['forEach', 'map', 'filter', 'some', 'every', 'find', 'findLastIndex', 'flatMap', 'reduce', 'reduceRight'].forEach(function (m) { var a = [0, 1, 2, 3, 4], out = []; var f = function () { var v = arguments[m.slice(0, 6) === 'reduce' ? 1 : 0]; if (!out.length) act[n](a); out.push(q(v)); return m === 'every' || m === 'filter' || m === 'map' && v; }; var r = A[m].call(a, f, 0); print(n, m, out.join(' '), q(r), a.length); }); });"#,
    r#"function K(n) { this.n = n; } var made; function S(n) { made = this; } class M extends Array { static get [Symbol.species]() { return S; } } var a = M.of(1, 2, 3); t(function () { return a.map(function (v) { return Object.keys(made).length + v; }); }); t(function () { return a.filter(function (v, i) { if (i === 1) Object.preventExtensions(made); return true; }); }); class Same extends Array { static get [Symbol.species]() { return function () { return b; }; } } var b = Same.of(1, 2, 3, 4); t(function () { return b.map(function (v) { return v * 10; }) === b; }); t(function () { return b; }); t(function () { return b.slice(1); }); t(function () { return b.filter(function (v) { return v > 20; }); }); t(function () { return Array.from.call(K, [1, 2]); }); t(function () { return Array.of.call(K, 1, 2); }); t(function () { return Array.from.call({}, [1, 2]); });"#,
    r#"(function (p, r) { var g = arguments; t(function () { return [A.indexOf.call(g, 'two'), A.map.call(g, q), A.slice.call(g, 1), A.includes.call(g, 1)]; }); p = 'shared'; r = 'both'; t(function () { return [A.indexOf.call(g, 'both'), A.join.call(g), A.concat.call([], A.slice.call(g)), A.lastIndexOf.call(g, 'shared')]; }); })(1, 'two', 3); var s = Object('abca'); s[7] = 'own'; t(function () { return [A.indexOf.call(s, 'c'), A.lastIndexOf.call(s, 'a'), A.includes.call(s, 'own'), A.map.call(s, q), A.join.call(s, '-')]; }); var o = {0: 'x', 1: 'y', length: 4, 3: 'z', 5: 'past'}; t(function () { return [A.indexOf.call(o, 'z'), A.includes.call(o, undefined), A.includes.call(o, 'past'), A.slice.call(o), A.join.call(o), A.reverse.call(o)]; }); t(function () { return [A.indexOf.call('hello', 'l'), A.includes.call(5, 1), A.filter.call('hello', function (c) { return c > 'h'; })]; });"#,
    r#"var said = []; function V(v) { this.v = v; } V.prototype.toString = function () { said.push(this.v); return this.v; }; t(function () { return [10, 9, 1, 100, -1, 1.5, 1e21, -0, NaN, Infinity].sort(); }); t(function () { return ['b', 'a', '\ud83d\ude00', '\uffff', '', 'ab', 'B', '10', '9'].sort(); }); t(function () { return ['10', 9, true, null, undefined, 1, 'nul', , 'null0', false, 'fals'].sort(); }); t(function () { return ['10', 9, true, null, undefined, 1, 'nul', , 'null0', false, 'fals'].toSorted(); }); t(function () { return [new V('b'), 'c', new V('a'), 1].sort().map(String); }); print(said.join()); said = []; t(function () { return ['c', 2, 1, new V('b')].toSorted().map(String); }); print(said.join()); t(function () { return ['b', Symbol('s'), 'a'].sort(); }); t(function () { return [Symbol('s')].sort(); }); t(function () { return [[2], [10], [1, 5]].sort(); }); var l = []; for (var i = 0; i < 300; i++) l.push(i * 7919 % 300); print(l.sort().join());"#,
    r#"var a = [1, 2, 3, 4, 5]; Object.freeze(a); t(function () { return [a.indexOf(3), a.includes(6), a.map(q), a.slice(1, 3), a.concat(a), a.toSorted(), a.toReversed(), a.with(1, 'w'), a.toSpliced(1, 2, 'n'), a.flat(), a.join('')]; }); a = [1, 2, 3]; a.name = 'n'; a[Symbol.iterator] = null; t(function () { return [a.indexOf(3), a.slice(), a.concat([a])]; }); a = [, , ,]; t(function () { return [a.indexOf(undefined), a.includes(undefined), a.concat(a).length, 0 in a.concat(a), 0 in a.toReversed(), 0 in a.slice(), a.flat(), a.map(q)]; }); a = [1, 2]; Object.setPrototypeOf(a, null); t(function () { return [A.indexOf.call(a, 2), A.map.call(a, q), A.includes.call(a, 3)]; });"#,
    // One element that is not plain in the middle of a row, for the methods that read and those that write.
    r#"var kinds = {getter: function (a) { Object.defineProperty(a, 2, {get: function () { log.push('get'); return 'got'; }, enumerable: true, configurable: true}); }, both: function (a) { var v = 'both'; Object.defineProperty(a, 2, {get: function () { log.push('get'); return v; }, set: function (w) { log.push('set ' + q(w)); v = w; }, enumerable: true, configurable: true}); }, fixed: function (a) { Object.defineProperty(a, 2, {value: 'fixed', writable: false, configurable: false}); }, readonly: function (a) { Object.defineProperty(a, 2, {value: 'read', writable: false}); }, hidden: function (a) { Object.defineProperty(a, 2, {value: 'hidden', enumerable: false}); }, frozen: Object.freeze, sealed: Object.seal, far: function (a) { a[100000] = 'far'; a.length = 6; } }, calls = {indexOf: ['got'], includes: ['both'], lastIndexOf: ['fixed'], find: [function (v) { return v === 'hidden'; }], map: [q], filter: [function () { return true; }], reduce: [function (x, v) { return x + q(v); }, ''], join: [], slice: [1], concat: [9], flat: [], toSorted: [], toReversed: [], with: [0, 'w'], toSpliced: [1, 0, 'n'], reverse: [], sort: [], fill: ['f'], copyWithin: [0, 1], splice: [1, 1], shift: [], unshift: ['u'], pop: [], push: ['p']}; Object.keys(kinds).forEach(function (kind) { Object.keys(calls).forEach(function (m) { var a = [5, 4, 3, 2, 1]; kinds[kind](a); t(function () { return A[m].apply(a, calls[m]); }, kind + ' ' + m); said('  ' + a.length + ' ' + Object.keys(a).join() + ' ' + q(a[0]) + q(a[1]) + q(a[3]) + q(a[4])); }); });"#,
    r#"[['got', 'getter'], ['read', 'fixed'], ['gone', 'none']].forEach(function (p) { var a = [], i; for (i = 0; i < 2500; i++) a.push(i); Object.defineProperty(a, 1500, {get: function () { log.push('get'); return 'got'; }, configurable: true}); Object.defineProperty(a, 1024, {value: 'read', writable: false}); t(function () { return [a.indexOf(p[0]), a.includes(p[0]), a.lastIndexOf(p[0]), a.indexOf(2400), a.indexOf(1500), a.includes(1024), a.indexOf(1023), a.indexOf(1025)]; }, p[1]); said(); });"#,
    // Each value looked for where only one other is, so that a wrong match has nothing to hide behind.
    r#"var each = [NaN, undefined, null, 0, -0, '', '0', 'NaN', false, 1, 1.5, 'a', A]; each.forEach(function (v) { ['includes', 'indexOf', 'lastIndexOf'].forEach(function (n) { t(function () { return each.map(function (w) { return Number([7, w][n](v)); }).join(' ') + ' hole ' + Number([7, , 8][n](v)); }, n + ' ' + q(v)); }); });"#,
    r#"var big = 1n << 70n, each = [1n, 1, '1', true, -1n, 0n, 0, -0, big, 1180591620717411303424, null, NaN]; each.forEach(function (v) { ['includes', 'indexOf', 'lastIndexOf'].forEach(function (n) { t(function () { return each.concat(BigInt('1180591620717411303424'), 2n - 1n, Object(1n)).map(function (w) { return Number([7, w][n](v)); }).join(' ') + ' hole ' + Number([7n, , 8n][n](v)); }, n + ' ' + typeof v + ' ' + String(v)); }); }); var a = []; for (var i = 0; i < 1100; i++) a.push(BigInt(i)); a.push(big); print(a.indexOf(1023n), a.indexOf(1024n), a.indexOf(1025), a.indexOf(1n << 70n), a.lastIndexOf(1n << 70n), a.includes(-1n), a.includes(1n << 70n, 1101)); print([10n, 9, 1n, '2', big, -1n, 0n, null, true].sort().map(String).join(), [10n, 9, 1n, '2', big, -1n].toSorted().map(String).join()); var o = Object(1n); print([o].indexOf(1n), [o].indexOf(o), [1n, , 2n].join('-'), [3n, 2n].toReversed().map(String).join());"#,
];

/// What stays unbuilt here.
const MUST_STOP: &[&str] = &[
    "print([1.5].toLocaleString());",
    // The text of a program's own function is not kept.
    "try { [1].with(function () {}, 1); [].with(function () {}, 1); } catch (e) { print(e.message); }",
];

/// The engine with the store lending its rows of elements.
fn lending(stress: u32) -> SgEngine {
    SgEngine::with_stress(stress).lending_elements()
}

/// The same, and writing plain elements in one step.
fn lending_and_putting(stress: u32) -> SgEngine {
    lending(stress).putting_elements()
}

/// As [`crate::as_chrome`], with every element looked up the general way, then with rows of them lent, and then with
/// direct writes too.
fn as_chrome(list: &str, programs: Vec<String>) {
    crate::as_chrome(list, programs.clone());
    as_chrome_in(list, programs.clone(), lending);
    as_chrome_in(list, programs, lending_and_putting);
}

/// As [`crate::as_chrome_unmoved`], all three ways too.
fn as_chrome_unmoved(list: &str, programs: Vec<String>) {
    crate::as_chrome_unmoved(list, programs.clone());
    against_recorded_at(list, list, programs.clone(), |want, got| want == got, &[0], lending);
    against_recorded_at(list, list, programs, |want, got| want == got, &[0], lending_and_putting);
}

#[test]
fn array_has_chromes_names_and_shape() {
    as_chrome("ARRAY_SHAPE", showing(ARRAY_SHAPE));
}

#[test]
fn array_from_answers_as_chrome_does() {
    as_chrome("ARRAY_FROM", showing(ARRAY_FROM));
}

#[test]
fn array_from_asks_the_iterable_in_chromes_order() {
    as_chrome("ARRAY_FROM_ORDER", showing(ARRAY_FROM_ORDER));
}

#[test]
fn array_flat_answers_as_chrome_does() {
    as_chrome("ARRAY_FLAT", showing(ARRAY_FLAT));
}

#[test]
fn array_copying_answers_as_chrome_does() {
    as_chrome("ARRAY_COPYING", showing(ARRAY_COPYING));
}

#[test]
fn array_messages_are_chromes() {
    as_chrome("ARRAY_MESSAGES", showing(ARRAY_MESSAGES));
}

#[test]
fn array_species_answers_as_chrome_does() {
    as_chrome("ARRAY_SPECIES", showing(ARRAY_SPECIES));
}

#[test]
fn array_reads_and_writes_in_chromes_order() {
    as_chrome("ARRAY_ORDER", showing(ARRAY_ORDER));
}

#[test]
fn array_holes_answer_as_chrome_does() {
    as_chrome("ARRAY_HOLES", showing(ARRAY_HOLES));
}

#[test]
fn array_large_lengths_answer_as_chrome_does() {
    as_chrome("ARRAY_LARGE", showing(ARRAY_LARGE));
}

#[test]
fn array_refused_changes_answer_as_chrome_does() {
    as_chrome("ARRAY_REFUSED", showing(ARRAY_REFUSED));
}

#[test]
fn array_changed_by_a_callback_answers_as_chrome_does() {
    as_chrome("ARRAY_CHANGED", showing(ARRAY_CHANGED));
}

#[test]
fn array_locale_text_answers_as_chrome_does() {
    as_chrome("ARRAY_LOCALE", showing(ARRAY_LOCALE));
}

#[test]
fn array_sorting_answers_as_chrome_does() {
    as_chrome("ARRAY_SORTING", showing(ARRAY_SORTING));
}

#[test]
fn array_random_steps_answer_as_chrome_does() {
    as_chrome_unmoved("ARRAY_RANDOM", random_programs(1..=100));
}

#[test]
fn array_elements_lent_or_not_answer_as_chrome_does() {
    as_chrome("ARRAY_LENT", showing(ARRAY_LENT));
}

/// How many times each call asks an object for a property of its own, for every element of `a`: with nothing lent, with
/// rows of elements lent, and with elements written in one step too.
const LOOKUPS: &[(&str, f64, f64, f64)] = &[
    ("a.forEach(yes)", 2.0, 0.0, 0.0),
    ("a.map(yes)", 2.0, 0.0, 0.0),
    ("a.filter(yes)", 2.0, 0.0, 0.0),
    ("a.every(yes)", 2.0, 0.0, 0.0),
    ("a.some(no)", 2.0, 0.0, 0.0),
    ("a.find(no)", 1.0, 0.0, 0.0),
    ("a.findIndex(no)", 1.0, 0.0, 0.0),
    ("a.findLast(no)", 1.0, 0.0, 0.0),
    ("a.reduce(yes)", 2.0, 0.0, 0.0),
    ("a.reduceRight(yes)", 2.0, 0.0, 0.0),
    ("a.indexOf(-1)", 2.0, 0.0, 0.0),
    ("a.lastIndexOf(-1)", 2.0, 0.0, 0.0),
    ("a.includes(-1)", 1.0, 0.0, 0.0),
    ("a.join()", 1.0, 0.0, 0.0),
    ("a.slice()", 2.0, 0.0, 0.0),
    ("a.concat(1)", 2.0, 0.0, 0.0),
    ("a.flat()", 2.0, 0.0, 0.0),
    ("a.flatMap(yes)", 2.0, 0.0, 0.0),
    ("a.toReversed()", 1.0, 0.0, 0.0),
    ("a.toSpliced(1, 1)", 1.0, 0.0, 0.0),
    ("a.with(1, 1)", 1.0, 0.0, 0.0),
    ("a.toSorted()", 3.0, 0.0, 0.0),
    // These write into an array the program may have changed.
    ("a.sort()", 5.0, 1.0, 0.0),
    ("a.reverse()", 3.0, 1.0, 0.0),
    ("a.fill(1)", 1.0, 1.0, 0.0),
    ("a.unshift(0)", 3.0, 1.0, 0.0),
    ("(function (b, n) { for (var i = 0; i < n; i++) b[i] = 1; })(a, a.length)", 1.0, 1.0, 0.0),
    ("(function (b, n) { for (var i = 0; i < n; i++) b[i] = 1; })([], a.length)", 5.0, 5.0, 0.0),
    ("(function (b, n) { for (var i = 0; i < n; i++) b[i] = 1; })(new Array(a.length), a.length)", 5.0, 5.0, 0.0),
    // What is left is finding `push` itself: on the array, then on its prototype.
    ("(function (b, n) { for (var i = 0; i < n; i++) b.push(1); })([], a.length)", 8.0, 8.0, 2.0),
    // `apply` copies the arguments out of a dense array in one go when its row is lent.
    ("[].push.apply([], a)", 6.0, 5.0, 0.0),
];

#[test]
fn array_methods_look_up_no_plain_element() {
    use sg_vm::{model::Model, Vm};
    let counted = on_script_thread(|| {
        let lookups = |call: &str, length: u32, lends: bool, puts: bool| {
            let mut vm = Vm::new(Model::new(1 << 17, 0)).unwrap();
            vm.set_native_stack(sg_engine::SCRIPT_THREAD_STACK_SIZE / 8 * 3);
            assert!(sg_builtins::install(&vm).is_ok());
            let run = |source: &str| {
                let program = vm.load(&sg_bytecode::compile(source, 1 << 20).expect("compiles")).expect("verifies");
                assert!(vm.run(program).is_ok(), "{source}");
                vm.scope().store().lookups()
            };
            vm.scope().store().lend_elements(lends);
            vm.scope().store().put_elements(puts);
            // From 1000 on, so that the text of each comes after the one before it and a sort compares each pair once.
            let made = run(&format!(
                "var a = []; for (var i = 0; i < {length}; i++) a.push(1000 + i); \
                 function yes(v) {{ return true; }} function no(v) {{ return false; }}"
            ));
            run(call) - made
        };
        let each = |call, lends, puts| (lookups(call, 500, lends, puts) - lookups(call, 100, lends, puts)) as f64 / 400.0;
        let ways = |call| (call, each(call, false, false), each(call, true, false), each(call, true, true));
        LOOKUPS.iter().map(|&(call, ..)| ways(call)).collect::<Vec<_>>()
    });
    assert_eq!(counted, LOOKUPS);
}

/// One call goes along a long row without calling anything, and can still be stopped.
#[test]
fn a_search_of_a_lent_row_stops_at_the_interrupt_word() {
    use sg_vm::{model::Model, Halt, Vm};
    use std::sync::{atomic::AtomicU64, Arc};
    for (work, long) in [("a.length", false), ("a.indexOf(1)", true), ("a.includes(1)", true)] {
        let mut vm = Vm::new(Model::new(1 << 17, 0)).unwrap();
        assert!(sg_builtins::install(&vm).is_ok());
        vm.scope().store().lend_elements(true);
        let load = |vm: &Vm<Model>, source: &str| {
            vm.load(&sg_bytecode::compile(source, 1 << 20).expect("compiles")).expect("verifies")
        };
        let make = load(&vm, "var a = []; for (var i = 0; i < 100000; i++) a.push(0);");
        assert!(vm.run(make).is_ok(), "nothing interrupts this one");
        vm.set_interrupt(Arc::new(AtomicU64::new(7)), 7);
        let program = load(&vm, work);
        assert_eq!(matches!(vm.run(program), Err(Halt::Interrupted)), long, "{work}");
    }
}

/// A few of them with a collection at every allocation, which takes a hundred times as long.
#[test]
fn array_random_steps_answer_as_chrome_does_while_the_heap_moves() {
    as_chrome("ARRAY_RANDOM_MOVED", random_programs(101..=112));
}

#[test]
fn what_array_lacks_stops_the_program() {
    must_stop(MUST_STOP);
}
