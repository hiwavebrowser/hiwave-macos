//! `Iterator`, the methods of `%IteratorPrototype%` with the objects they return, and `Math.sumPrecise`.
use super::*;

/// Stands before each program. `I` makes an iterator that writes down everything that is read and called on it, in
/// order; `T` prints what a function returns or throws, and what was written down meanwhile. The options of `I`: `nx`
/// and `rt` do the work of `next` and `return`, `nextIs` and `returnIs` take their place, `no` leaves `return` out, and
/// `own: false` makes an iterator that does not inherit from `Iterator.prototype`.
const PRELUDE: &str = r#"var L = [];
function flush() { var s = L.join(' '); L = []; return s; }
function shown(r) { return r === null || typeof r !== 'object' ? String(r) : 'done' in r ? Object.keys(r).join() + '=' + shown(r.value) + ',' + r.done : Array.isArray(r) ? '[' + r.map(shown).join() + ']' : Object.prototype.toString.call(r); }
function T(f) { var r; try { r = shown(f()); } catch (e) { r = e && e.name ? e.name + ': ' + e.message : 'threw ' + e; } print(r, '|', flush()); }
function thrower(what) { return function () { throw what; }; }
function C() { L.push('cb(' + [].slice.call(arguments).join() + ')' + (this === globalThis)); return 0; }
function I(n, values, o) {
  o = o || {}; var i = 0;
  var it = {get next() { L.push(n + '.next'); return 'nextIs' in o ? o.nextIs : function () {
    L.push(n + '()' + (arguments.length || '')); if (o.nx) return o.nx.call(this, i++);
    var d = i >= values.length, v = values[i++]; return {get done() { L.push('done'); return d; }, get value() { L.push('value'); return v; }}; }; }};
  if (!o.no) Object.defineProperty(it, 'return', {get: function () { L.push(n + '.return'); return 'returnIs' in o ? o.returnIs : function () {
    L.push(n + '.return()' + (arguments.length || '')); return o.rt ? o.rt.call(this) : {get done() { L.push('rdone'); return true; }}; }; }});
  if (o.own !== false) Object.setPrototypeOf(it, Iterator.prototype);
  return it;
}
"#;

/// What Chrome's message quotes the program's source for must stop.
const MUST_STOP: &[&str] = &[
    // The message names the function by its source.
    "try { [1].values().take(function (a) { return a; }); print('taken'); } catch (e) { print(e.message); }",
    // And here the call: `Math.sumPrecise is not a function`.
    "try { Math.sumPrecise({[Symbol.iterator]: function () { return {next: 5}; }}); print('added'); } catch (e) { print(e.message); }",
];

/// The objects: names, their order, `length` and `name`, subclasses, `Symbol.iterator`, `Symbol.dispose`, and how messages name an iterator.
const SHAPE: &[&str] = &[
    r#"function describe(what, o) { Reflect.ownKeys(o).forEach(function (k) { var d = Object.getOwnPropertyDescriptor(o, k);
  function f(x) { return typeof x === 'function' ? x.name + '/' + x.length + ('prototype' in x ? ' new' : '') : typeof x === 'object' ? 'object' : String(x); }
  print(what, String(k), (d.writable ? 'w' : '') + (d.enumerable ? 'e' : '') + (d.configurable ? 'c' : ''), 'value' in d ? f(d.value) : 'get ' + f(d.get) + ' set ' + f(d.set)); }); }
describe('Iterator', Iterator); describe('prototype', Iterator.prototype); describe('global', {Iterator: Iterator});
var helper = [1].values().map(function (x) { return x; }), HP = Object.getPrototypeOf(helper); describe('helper', HP);
var wrapped = Iterator.from({next: function () {}}), WP = Object.getPrototypeOf(wrapped); describe('wrapped', WP);
print(Object.getPrototypeOf(HP) === Iterator.prototype, Object.getPrototypeOf(WP) === Iterator.prototype, Object.getPrototypeOf(Object.getPrototypeOf([].values())) === Iterator.prototype, Object.getPrototypeOf(Iterator.prototype) === Object.prototype, Object.getPrototypeOf(Iterator) === Function.prototype);
print(Reflect.ownKeys(helper).length, Reflect.ownKeys(wrapped).length, Object.isExtensible(helper), Object.isExtensible(HP), Object.getPrototypeOf(Iterator.concat()) === HP);
print([Iterator.prototype, helper, wrapped, [].values(), Object.create(Iterator.prototype)].map(function (o) { return Object.prototype.toString.call(o) + o; }).join());
print(typeof Iterator.zip, typeof Iterator.zipKeyed, typeof Iterator.range, 'chunks' in helper, 'includes' in helper, 'join' in helper, typeof [].values().map);"#,
    r#"T(function () { return Iterator(); }); T(function () { return new Iterator(); }); T(function () { return Reflect.construct(Iterator, [], Iterator); });
T(function () { class A extends Iterator { next() { return {done: true, value: 0}; } } var a = new A(); return [a instanceof Iterator, a instanceof A, a[Symbol.iterator]() === a, a.toArray().length, a.constructor === Iterator, Object.prototype.toString.call(a), Reflect.ownKeys(a).length]; });
T(function () { class A extends Iterator { constructor() { super(1, 2); this.x = 1; } } class B extends A {} return [new B().x, new B() instanceof A]; });
T(function () { return Reflect.construct(Iterator, [], function () {}) instanceof Iterator; });
T(function () { function F() {} F.prototype = null; return Object.getPrototypeOf(Reflect.construct(Iterator, [], F)) === Iterator.prototype; });
T(function () { var F = (function () {}).bind(); Object.defineProperty(F, 'prototype', {get: function () { L.push('prototype'); return Array.prototype; }}); return Object.getPrototypeOf(Reflect.construct(Iterator, [], F)) === Array.prototype; });
[Iterator.from, Iterator.concat, Iterator.prototype.map, Iterator.prototype.toArray].forEach(function (f) { try { new f(C); } catch (e) { print(e.name); } });
T(function () { return [[].values() instanceof Iterator, ''[Symbol.iterator]() instanceof Iterator, Object.create(Iterator.prototype) instanceof Iterator]; });
T(function () { Iterator.prototype.mine = 5; return [[].values().mine, [].values().take(1).mine]; });
T(function () { Object.freeze(Iterator.prototype); var o = Object.create(Iterator.prototype); o.map = 1; return typeof o.map; });
T(function () { return [delete Iterator.prototype.map, delete Iterator.prototype.constructor, delete Iterator.prototype[Symbol.toStringTag]]; });"#,
    r#"T(function () { return [Iterator.prototype.constructor === Iterator, Iterator.prototype[Symbol.toStringTag], [].values().constructor === Iterator]; });
T(function () { return delete Iterator.prototype[Symbol.toStringTag] && Object.prototype.toString.call([1].values().map(C)) + Object.prototype.toString.call(Iterator.prototype); });
T(function () { Object.defineProperty(Iterator.prototype, 'constructor', {value: 7}); return [Iterator.prototype.constructor, [].values().constructor]; });
T(function () { return Object.getOwnPropertyDescriptor(Iterator.prototype, 'constructor').value; });
T(function () { delete Iterator.prototype.reduce; return [].values().reduce; }); T(function () { Iterator.prototype.take = 5; return [].values().take; });
T(function () { Iterator = 5; return [Iterator, delete globalThis.Iterator, typeof Iterator]; });"#,
    r#"var S = Iterator.prototype[Symbol.iterator], D = Iterator.prototype[Symbol.dispose];
print(S.call(5), typeof S.call(5), S.call(undefined), S.call('s'), (function () { return typeof S.call(this); })());
T(function () { return D.call(I('a', [])); }); T(function () { return D.call(I('a', []), 1, 2); }); T(function () { return D.call(I('a', [], {no: 1})); });
T(function () { return D.call(I('a', [], {rt: function () { return 5; }})); }); T(function () { return D.call(I('a', [], {returnIs: 5})); }); T(function () { return D.call(I('a', [], {returnIs: null})); });
T(function () { return D.call(I('a', [], {rt: thrower('rt')})); }); T(function () { return D.call(5); }); T(function () { return D.call('s'); }); T(function () { return D.call(undefined); }); T(function () { return D.call(null); });
T(function () { Number.prototype.return = function () { 'use strict'; L.push(typeof this); }; return D.call(5); });
T(function () { var h = I('a', [1, 2]).map(C); h.next(); h[Symbol.dispose](); return h.next(); }); T(function () { return [].values()[Symbol.dispose](); });
T(function () { var w = Iterator.from(I('a', [1, 2], {own: false})); w[Symbol.dispose](); return w.next(); });"#,
    r#"var HP = Object.getPrototypeOf([].values().map(C)), AP = Object.getPrototypeOf([].values());
var iterators = [[].values(), [].values().map(C), Iterator.from({}), Iterator.prototype, Object.create(Iterator.prototype), new (class Mine extends Iterator {})(), Object.getPrototypeOf([].values().map(C)), Object.getPrototypeOf(Iterator.from({})), ''[Symbol.iterator]()];
iterators.forEach(function (v) { T(function () { return HP.next.call(v); }); T(function () { return AP.next.call(v); }); T(function () { return Date.prototype.getTime.call(v); }); T(function () { return Iterator.prototype.take.call({}, v); }); T(function () { return Object.assign({}, v).next; }); T(function () { return Object.defineProperty(Object.freeze(v), 'x', {value: 1}); }); T(function () { 'use strict'; v.next = 5; return v.next; }); });"#,
];

/// `constructor` and the tag, which are accessors: their setters called directly and by assigning.
const SETTERS: &[&str] = &[
    r#"[Symbol.toStringTag, 'constructor'].forEach(function (k) { var d = Object.getOwnPropertyDescriptor(Iterator.prototype, k); print('## ' + String(k));
  function own(o) { return JSON.stringify(Object.getOwnPropertyDescriptor(o, k)); }
  function set(o) { var r = d.set.call(o, 'x'); return [r, own(o)]; }
  function one(p) { return Object.defineProperty({}, k, p); }
  [undefined, null, 5, 's', {}, Iterator.prototype].forEach(function (v) { T(function () { var g = d.get.call(v); return typeof g === 'string' ? g : g === Iterator; }); });
  [undefined, null, 5, 's', Symbol('q'), true, Iterator.prototype].forEach(function (v) { T(function () { return d.set.call(v, 'x'); }); });
  T(function () { return set({}); }); T(function () { return set([]); }); T(function () { return set(one({value: 1, writable: true})); }); T(function () { return set(one({value: 1})); });
  T(function () { return set(Object.freeze({})); }); T(function () { return set(Object.preventExtensions(one({value: 1, writable: true}))); }); T(function () { return set(one({get: function () { return 1; }})); });
  T(function () { var o = one({set: function (v) { L.push('own setter', v, this === o); }}); return d.set.call(o, 'x'); }); T(function () { return d.set.call(one({set: thrower('from the setter')}), 'x'); });
  T(function () { var o = Object.create(one({set: thrower('inherited')})); return set(o); }); T(function () { var o = Object.create(one({value: 1})); return set(o); });
  T(function () { return d.set.call({}); }); T(function () { var o = {}; d.set.call(o); return own(o) + (k in o); }); T(function () { return d.set.call.length; });
});"#,
    r#"[Symbol.toStringTag, 'constructor'].forEach(function (k) { print('## ' + String(k));
  function own(o) { return JSON.stringify(Object.getOwnPropertyDescriptor(o, k)); }
  T(function () { var o = Object.create(Iterator.prototype); o[k] = 'mine'; return own(o) + o[k]; });
  T(function () { 'use strict'; Iterator.prototype[k] = 'z'; return 'assigned'; }); T(function () { Iterator.prototype[k] = 'z'; return 'assigned'; });
  T(function () { return Reflect.set(Iterator.prototype, k, 1); }); T(function () { var r = {}; return [Reflect.set(Iterator.prototype, k, 1, r), own(r)]; }); T(function () { var r = {}; return [Reflect.set(Object.create(Iterator.prototype), k, 1, r), own(r)]; });
  T(function () { var a = [].values(); a[k] = 'on it'; return own(a) + Object.prototype.toString.call(a); }); T(function () { var h = [].values().map(C); h[k] = 'on it'; return own(h) + Object.prototype.toString.call(h); });
  T(function () { var h = Object.getPrototypeOf([].values().map(C)); h[k] = 'on the prototype'; return own(h); });
  T(function () { class A extends Iterator {} return own(A.prototype) + own(new A()); }); T(function () { class A extends Iterator { [k] = 'field'; } return own(new A()); });
  T(function () { 'use strict'; var o = Object.freeze(Object.create(Iterator.prototype)); o[k] = 1; });
});"#,
];

/// Each method's arguments and what it closes when they are wrong; then those that go through the iterator at once.
const NOW: &[&str] = &[
    r#"['reduce', 'toArray', 'forEach', 'some', 'every', 'find', 'map', 'filter', 'take', 'drop', 'flatMap'].forEach(function (m) { print('## ' + m);
  var P = Iterator.prototype[m], good = m === 'take' || m === 'drop' ? 1 : function () { return []; };
  [undefined, null, 5, 's', Symbol('q')].forEach(function (v) { T(function () { return P.call(v, good); }); T(function () { return P.call(v, 'bad'); }); });
  T(function () { return typeof P.call({}, good); }); T(function () { return P.call({get next() { throw 'next'; }, get return() { L.push('return'); }}, good); });
  if (m === 'toArray') return;
  [undefined, null, 5, 's', true, {}, [], NaN, -1, -0.5, '2', Infinity, -Infinity, Symbol('q')].forEach(function (a) { T(function () { return I('a', [1, 2, 3])[m](a); }); }); T(function () { return I('a', [1, 2, 3])[m](); });
  T(function () { return P.call({next: 5}, good); }); T(function () { return P.call({}, 'bad'); });
  var bad = {valueOf: thrower('outer')}; [{rt: thrower('inner')}, {returnIs: 5}, {returnIs: null}, {no: 1}, {rt: function () { return 5; }}].forEach(function (o) { T(function () { return I('a', [1], o)[m](bad); }); });
});"#,
    r#"['reduce'].forEach(function (m) { function t() { return true; } function f() { return false; }
  T(function () { return I('a', [1, 2, 3])[m](C); }); T(function () { return I('a', [1, 2, 3])[m](t); }); T(function () { return I('a', [])[m](C); }); T(function () { return I('a', [1])[m](C); }); T(function () { return I('a', ['x', undefined, null])[m](C, 'initial'); });
  T(function () { return I('a', [1, 2])[m](thrower('cb')); }); T(function () { return I('a', [1, 2], {rt: thrower('inner')})[m](thrower('cb')); }); T(function () { return I('a', [1, 2], {returnIs: 5})[m](thrower('cb')); }); T(function () { return I('a', [1, 2], {rt: function () { return 5; }})[m](thrower('cb')); });
  [t, f].forEach(function (by) { [{rt: thrower('inner')}, {rt: function () { return 5; }}, {rt: function () {}}, {no: 1}, {returnIs: 5}, {returnIs: null}, {returnIs: undefined}, {returnIs: {}}].forEach(function (o) { T(function () { return I('a', [1, 2], o)[m](by); }); }); });
  [{nx: thrower('next')}, {nx: function () { return 5; }}, {nx: function () {}}, {nx: function () { return {get done() { throw 'done'; }}; }}, {nx: function () { return {get value() { throw 'value'; }}; }}, {nextIs: 5}, {nextIs: null}, {nextIs: undefined}, {nextIs: {}}].forEach(function (o) { T(function () { return I('a', [], o)[m](C); }); });
  T(function () { return [1, 2].values()[m](function () { 'use strict'; L.push(typeof this, arguments.length); return 1; }); });
  T(function () { var it = function () {}, n = 0; it.next = function () { return {done: n > 2 ? 'yes' : '', value: n++}; }; return Iterator.prototype[m].call(it, C); });
});"#,
    r#"['toArray'].forEach(function (m) { function t() { return true; } function f() { return false; }
  T(function () { return I('a', [1, 2, 3])[m](C); }); T(function () { return I('a', [1, 2, 3])[m](t); }); T(function () { return I('a', [])[m](C); }); T(function () { return I('a', [1])[m](C); }); T(function () { return I('a', ['x', undefined, null])[m](C, 'initial'); });
  T(function () { return I('a', [1, 2])[m](thrower('cb')); }); T(function () { return I('a', [1, 2], {rt: thrower('inner')})[m](thrower('cb')); }); T(function () { return I('a', [1, 2], {returnIs: 5})[m](thrower('cb')); }); T(function () { return I('a', [1, 2], {rt: function () { return 5; }})[m](thrower('cb')); });
  [t, f].forEach(function (by) { [{rt: thrower('inner')}, {rt: function () { return 5; }}, {rt: function () {}}, {no: 1}, {returnIs: 5}, {returnIs: null}, {returnIs: undefined}, {returnIs: {}}].forEach(function (o) { T(function () { return I('a', [1, 2], o)[m](by); }); }); });
  [{nx: thrower('next')}, {nx: function () { return 5; }}, {nx: function () {}}, {nx: function () { return {get done() { throw 'done'; }}; }}, {nx: function () { return {get value() { throw 'value'; }}; }}, {nextIs: 5}, {nextIs: null}, {nextIs: undefined}, {nextIs: {}}].forEach(function (o) { T(function () { return I('a', [], o)[m](C); }); });
  T(function () { return [1, 2].values()[m](function () { 'use strict'; L.push(typeof this, arguments.length); return 1; }); });
  T(function () { var it = function () {}, n = 0; it.next = function () { return {done: n > 2 ? 'yes' : '', value: n++}; }; return Iterator.prototype[m].call(it, C); });
});"#,
    r#"['forEach'].forEach(function (m) { function t() { return true; } function f() { return false; }
  T(function () { return I('a', [1, 2, 3])[m](C); }); T(function () { return I('a', [1, 2, 3])[m](t); }); T(function () { return I('a', [])[m](C); }); T(function () { return I('a', [1])[m](C); }); T(function () { return I('a', ['x', undefined, null])[m](C, 'initial'); });
  T(function () { return I('a', [1, 2])[m](thrower('cb')); }); T(function () { return I('a', [1, 2], {rt: thrower('inner')})[m](thrower('cb')); }); T(function () { return I('a', [1, 2], {returnIs: 5})[m](thrower('cb')); }); T(function () { return I('a', [1, 2], {rt: function () { return 5; }})[m](thrower('cb')); });
  [t, f].forEach(function (by) { [{rt: thrower('inner')}, {rt: function () { return 5; }}, {rt: function () {}}, {no: 1}, {returnIs: 5}, {returnIs: null}, {returnIs: undefined}, {returnIs: {}}].forEach(function (o) { T(function () { return I('a', [1, 2], o)[m](by); }); }); });
  [{nx: thrower('next')}, {nx: function () { return 5; }}, {nx: function () {}}, {nx: function () { return {get done() { throw 'done'; }}; }}, {nx: function () { return {get value() { throw 'value'; }}; }}, {nextIs: 5}, {nextIs: null}, {nextIs: undefined}, {nextIs: {}}].forEach(function (o) { T(function () { return I('a', [], o)[m](C); }); });
  T(function () { return [1, 2].values()[m](function () { 'use strict'; L.push(typeof this, arguments.length); return 1; }); });
  T(function () { var it = function () {}, n = 0; it.next = function () { return {done: n > 2 ? 'yes' : '', value: n++}; }; return Iterator.prototype[m].call(it, C); });
});"#,
    r#"['some'].forEach(function (m) { function t() { return true; } function f() { return false; }
  T(function () { return I('a', [1, 2, 3])[m](C); }); T(function () { return I('a', [1, 2, 3])[m](t); }); T(function () { return I('a', [])[m](C); }); T(function () { return I('a', [1])[m](C); }); T(function () { return I('a', ['x', undefined, null])[m](C, 'initial'); });
  T(function () { return I('a', [1, 2])[m](thrower('cb')); }); T(function () { return I('a', [1, 2], {rt: thrower('inner')})[m](thrower('cb')); }); T(function () { return I('a', [1, 2], {returnIs: 5})[m](thrower('cb')); }); T(function () { return I('a', [1, 2], {rt: function () { return 5; }})[m](thrower('cb')); });
  [t, f].forEach(function (by) { [{rt: thrower('inner')}, {rt: function () { return 5; }}, {rt: function () {}}, {no: 1}, {returnIs: 5}, {returnIs: null}, {returnIs: undefined}, {returnIs: {}}].forEach(function (o) { T(function () { return I('a', [1, 2], o)[m](by); }); }); });
  [{nx: thrower('next')}, {nx: function () { return 5; }}, {nx: function () {}}, {nx: function () { return {get done() { throw 'done'; }}; }}, {nx: function () { return {get value() { throw 'value'; }}; }}, {nextIs: 5}, {nextIs: null}, {nextIs: undefined}, {nextIs: {}}].forEach(function (o) { T(function () { return I('a', [], o)[m](C); }); });
  T(function () { return [1, 2].values()[m](function () { 'use strict'; L.push(typeof this, arguments.length); return 1; }); });
  T(function () { var it = function () {}, n = 0; it.next = function () { return {done: n > 2 ? 'yes' : '', value: n++}; }; return Iterator.prototype[m].call(it, C); });
});"#,
    r#"['every'].forEach(function (m) { function t() { return true; } function f() { return false; }
  T(function () { return I('a', [1, 2, 3])[m](C); }); T(function () { return I('a', [1, 2, 3])[m](t); }); T(function () { return I('a', [])[m](C); }); T(function () { return I('a', [1])[m](C); }); T(function () { return I('a', ['x', undefined, null])[m](C, 'initial'); });
  T(function () { return I('a', [1, 2])[m](thrower('cb')); }); T(function () { return I('a', [1, 2], {rt: thrower('inner')})[m](thrower('cb')); }); T(function () { return I('a', [1, 2], {returnIs: 5})[m](thrower('cb')); }); T(function () { return I('a', [1, 2], {rt: function () { return 5; }})[m](thrower('cb')); });
  [t, f].forEach(function (by) { [{rt: thrower('inner')}, {rt: function () { return 5; }}, {rt: function () {}}, {no: 1}, {returnIs: 5}, {returnIs: null}, {returnIs: undefined}, {returnIs: {}}].forEach(function (o) { T(function () { return I('a', [1, 2], o)[m](by); }); }); });
  [{nx: thrower('next')}, {nx: function () { return 5; }}, {nx: function () {}}, {nx: function () { return {get done() { throw 'done'; }}; }}, {nx: function () { return {get value() { throw 'value'; }}; }}, {nextIs: 5}, {nextIs: null}, {nextIs: undefined}, {nextIs: {}}].forEach(function (o) { T(function () { return I('a', [], o)[m](C); }); });
  T(function () { return [1, 2].values()[m](function () { 'use strict'; L.push(typeof this, arguments.length); return 1; }); });
  T(function () { var it = function () {}, n = 0; it.next = function () { return {done: n > 2 ? 'yes' : '', value: n++}; }; return Iterator.prototype[m].call(it, C); });
});"#,
    r#"['find'].forEach(function (m) { function t() { return true; } function f() { return false; }
  T(function () { return I('a', [1, 2, 3])[m](C); }); T(function () { return I('a', [1, 2, 3])[m](t); }); T(function () { return I('a', [])[m](C); }); T(function () { return I('a', [1])[m](C); }); T(function () { return I('a', ['x', undefined, null])[m](C, 'initial'); });
  T(function () { return I('a', [1, 2])[m](thrower('cb')); }); T(function () { return I('a', [1, 2], {rt: thrower('inner')})[m](thrower('cb')); }); T(function () { return I('a', [1, 2], {returnIs: 5})[m](thrower('cb')); }); T(function () { return I('a', [1, 2], {rt: function () { return 5; }})[m](thrower('cb')); });
  [t, f].forEach(function (by) { [{rt: thrower('inner')}, {rt: function () { return 5; }}, {rt: function () {}}, {no: 1}, {returnIs: 5}, {returnIs: null}, {returnIs: undefined}, {returnIs: {}}].forEach(function (o) { T(function () { return I('a', [1, 2], o)[m](by); }); }); });
  [{nx: thrower('next')}, {nx: function () { return 5; }}, {nx: function () {}}, {nx: function () { return {get done() { throw 'done'; }}; }}, {nx: function () { return {get value() { throw 'value'; }}; }}, {nextIs: 5}, {nextIs: null}, {nextIs: undefined}, {nextIs: {}}].forEach(function (o) { T(function () { return I('a', [], o)[m](C); }); });
  T(function () { return [1, 2].values()[m](function () { 'use strict'; L.push(typeof this, arguments.length); return 1; }); });
  T(function () { var it = function () {}, n = 0; it.next = function () { return {done: n > 2 ? 'yes' : '', value: n++}; }; return Iterator.prototype[m].call(it, C); });
});"#,
    r#"function add(a, b, i) { L.push(a, b, i); return a + b; }
T(function () { return I('a', [1, 2, 3]).reduce(add); }); T(function () { return I('a', [1, 2, 3]).reduce(add, 10); }); T(function () { return I('a', [1, 2, 3]).reduce(add, undefined); }); T(function () { return I('a', []).reduce(add, undefined); }); T(function () { return I('a', [7]).reduce(add); }); T(function () { return I('a', []).reduce(add); });
T(function () { return ['a', 'b'].values().reduce(function (a, b) { return {both: a.both + b}; }, {both: ''}).both; });
T(function () { return [3, , 5].values().toArray().length; }); T(function () { return 1 in [3, , 5].values().toArray(); }); T(function () { return 'aé😀'[Symbol.iterator]().toArray(); });
T(function () { var a = [], s = 0; for (var i = 0; i < 2000; i++) a.push(i); a.values().forEach(function (v, k) { s += v * k; }); return [s, a.values().toArray().length, a.values().find(function (v) { return v > 1500; }), a.values().some(function (v) { return v < 0; }), a.values().every(function (v) { return v < 5000; })]; });
T(function () { Object.defineProperty(Array.prototype, 0, {set: function () { L.push('setter'); }, configurable: true}); var r = [1].values().toArray(); delete Array.prototype[0]; return r; });
T(function () { return [1, 2, 3].values().forEach(function (v) { L.push(v); return false; }); }); T(function () { return [1, 0].values().find(function (v) { return !v; }); }); T(function () { return [1].values().find(function (v) { return !v; }); });
T(function () { var it = [1, 2, 3, 4].values(); return [it.some(function (v) { return v === 2; }), it.next().value]; });"#,
];

/// The lazy methods: to the end, returned from, failing at each place, called while at work, `take` and `drop`, chains.
const LAZY: &[&str] = &[
    r#"var F = {map: function (x) { L.push('cb(' + [].slice.call(arguments).join() + ')'); return x * 2; }, filter: function (x) { L.push('cb(' + [].slice.call(arguments).join() + ')'); return x % 2; }, take: 2, drop: 1, flatMap: function (x) { L.push('cb(' + [].slice.call(arguments).join() + ')'); return I('i' + x, [x, x + 10]); }};
['map'].forEach(function (m) {
  var h; function make(o, v) { h = I('a', v || [1, 2, 3], o)[m](F[m]); L.push('made'); T(function () {}); } function N() { T(function () { return h.next(1, 2); }); } function R() { T(function () { return h.return(9); }); }
  print('- to the end'); make(); for (var i = 0; i < 8; i++) N(); R(); N(); print('- return first'); make(); R(); R(); N(); print('- return midway'); make(); N(); R(); R(); N();
  print('- return fails'); [{rt: thrower('inner')}, {rt: function () { return 5; }}, {rt: function () {}}, {no: 1}, {returnIs: null}, {returnIs: undefined}, {returnIs: 5}].forEach(function (o) { make(o); R(); R(); N(); make(o); N(); R(); R(); N(); });
  print('- next fails'); [{nx: thrower('next')}, {nx: function () { return 5; }}, {nx: function () { return null; }}, {nextIs: 5}, {nextIs: undefined}, {nx: function () { return {get done() { throw 'done'; }}; }}, {nx: function () { return {get value() { throw 'value'; }}; }}].forEach(function (o) { make(o); N(); N(); R(); });
  print('- fails later'); make({nx: function (i) { if (i > 1) throw 'late'; return {value: i, done: false}; }}); N(); N(); N(); N(); R(); print('- empty'); make({}, []); N(); N(); R();
});"#,
    r#"var F = {map: function (x) { L.push('cb(' + [].slice.call(arguments).join() + ')'); return x * 2; }, filter: function (x) { L.push('cb(' + [].slice.call(arguments).join() + ')'); return x % 2; }, take: 2, drop: 1, flatMap: function (x) { L.push('cb(' + [].slice.call(arguments).join() + ')'); return I('i' + x, [x, x + 10]); }};
['filter'].forEach(function (m) {
  var h; function make(o, v) { h = I('a', v || [1, 2, 3], o)[m](F[m]); L.push('made'); T(function () {}); } function N() { T(function () { return h.next(1, 2); }); } function R() { T(function () { return h.return(9); }); }
  print('- to the end'); make(); for (var i = 0; i < 8; i++) N(); R(); N(); print('- return first'); make(); R(); R(); N(); print('- return midway'); make(); N(); R(); R(); N();
  print('- return fails'); [{rt: thrower('inner')}, {rt: function () { return 5; }}, {rt: function () {}}, {no: 1}, {returnIs: null}, {returnIs: undefined}, {returnIs: 5}].forEach(function (o) { make(o); R(); R(); N(); make(o); N(); R(); R(); N(); });
  print('- next fails'); [{nx: thrower('next')}, {nx: function () { return 5; }}, {nx: function () { return null; }}, {nextIs: 5}, {nextIs: undefined}, {nx: function () { return {get done() { throw 'done'; }}; }}, {nx: function () { return {get value() { throw 'value'; }}; }}].forEach(function (o) { make(o); N(); N(); R(); });
  print('- fails later'); make({nx: function (i) { if (i > 1) throw 'late'; return {value: i, done: false}; }}); N(); N(); N(); N(); R(); print('- empty'); make({}, []); N(); N(); R();
});"#,
    r#"var F = {map: function (x) { L.push('cb(' + [].slice.call(arguments).join() + ')'); return x * 2; }, filter: function (x) { L.push('cb(' + [].slice.call(arguments).join() + ')'); return x % 2; }, take: 2, drop: 1, flatMap: function (x) { L.push('cb(' + [].slice.call(arguments).join() + ')'); return I('i' + x, [x, x + 10]); }};
['take'].forEach(function (m) {
  var h; function make(o, v) { h = I('a', v || [1, 2, 3], o)[m](F[m]); L.push('made'); T(function () {}); } function N() { T(function () { return h.next(1, 2); }); } function R() { T(function () { return h.return(9); }); }
  print('- to the end'); make(); for (var i = 0; i < 8; i++) N(); R(); N(); print('- return first'); make(); R(); R(); N(); print('- return midway'); make(); N(); R(); R(); N();
  print('- return fails'); [{rt: thrower('inner')}, {rt: function () { return 5; }}, {rt: function () {}}, {no: 1}, {returnIs: null}, {returnIs: undefined}, {returnIs: 5}].forEach(function (o) { make(o); R(); R(); N(); make(o); N(); R(); R(); N(); });
  print('- next fails'); [{nx: thrower('next')}, {nx: function () { return 5; }}, {nx: function () { return null; }}, {nextIs: 5}, {nextIs: undefined}, {nx: function () { return {get done() { throw 'done'; }}; }}, {nx: function () { return {get value() { throw 'value'; }}; }}].forEach(function (o) { make(o); N(); N(); R(); });
  print('- fails later'); make({nx: function (i) { if (i > 1) throw 'late'; return {value: i, done: false}; }}); N(); N(); N(); N(); R(); print('- empty'); make({}, []); N(); N(); R();
});"#,
    r#"var F = {map: function (x) { L.push('cb(' + [].slice.call(arguments).join() + ')'); return x * 2; }, filter: function (x) { L.push('cb(' + [].slice.call(arguments).join() + ')'); return x % 2; }, take: 2, drop: 1, flatMap: function (x) { L.push('cb(' + [].slice.call(arguments).join() + ')'); return I('i' + x, [x, x + 10]); }};
['drop'].forEach(function (m) {
  var h; function make(o, v) { h = I('a', v || [1, 2, 3], o)[m](F[m]); L.push('made'); T(function () {}); } function N() { T(function () { return h.next(1, 2); }); } function R() { T(function () { return h.return(9); }); }
  print('- to the end'); make(); for (var i = 0; i < 8; i++) N(); R(); N(); print('- return first'); make(); R(); R(); N(); print('- return midway'); make(); N(); R(); R(); N();
  print('- return fails'); [{rt: thrower('inner')}, {rt: function () { return 5; }}, {rt: function () {}}, {no: 1}, {returnIs: null}, {returnIs: undefined}, {returnIs: 5}].forEach(function (o) { make(o); R(); R(); N(); make(o); N(); R(); R(); N(); });
  print('- next fails'); [{nx: thrower('next')}, {nx: function () { return 5; }}, {nx: function () { return null; }}, {nextIs: 5}, {nextIs: undefined}, {nx: function () { return {get done() { throw 'done'; }}; }}, {nx: function () { return {get value() { throw 'value'; }}; }}].forEach(function (o) { make(o); N(); N(); R(); });
  print('- fails later'); make({nx: function (i) { if (i > 1) throw 'late'; return {value: i, done: false}; }}); N(); N(); N(); N(); R(); print('- empty'); make({}, []); N(); N(); R();
});"#,
    r#"var F = {map: function (x) { L.push('cb(' + [].slice.call(arguments).join() + ')'); return x * 2; }, filter: function (x) { L.push('cb(' + [].slice.call(arguments).join() + ')'); return x % 2; }, take: 2, drop: 1, flatMap: function (x) { L.push('cb(' + [].slice.call(arguments).join() + ')'); return I('i' + x, [x, x + 10]); }};
['flatMap'].forEach(function (m) {
  var h; function make(o, v) { h = I('a', v || [1, 2, 3], o)[m](F[m]); L.push('made'); T(function () {}); } function N() { T(function () { return h.next(1, 2); }); } function R() { T(function () { return h.return(9); }); }
  print('- to the end'); make(); for (var i = 0; i < 8; i++) N(); R(); N(); print('- return first'); make(); R(); R(); N(); print('- return midway'); make(); N(); R(); R(); N();
  print('- return fails'); [{rt: thrower('inner')}, {rt: function () { return 5; }}, {rt: function () {}}, {no: 1}, {returnIs: null}, {returnIs: undefined}, {returnIs: 5}].forEach(function (o) { make(o); R(); R(); N(); make(o); N(); R(); R(); N(); });
  print('- next fails'); [{nx: thrower('next')}, {nx: function () { return 5; }}, {nx: function () { return null; }}, {nextIs: 5}, {nextIs: undefined}, {nx: function () { return {get done() { throw 'done'; }}; }}, {nx: function () { return {get value() { throw 'value'; }}; }}].forEach(function (o) { make(o); N(); N(); R(); });
  print('- fails later'); make({nx: function (i) { if (i > 1) throw 'late'; return {value: i, done: false}; }}); N(); N(); N(); N(); R(); print('- empty'); make({}, []); N(); N(); R();
});"#,
    r#"['map', 'filter', 'flatMap'].forEach(function (m) { print('## ' + m); var h; function N() { T(function () { return h.next(); }); } function R() { T(function () { return h.return(); }); }
  h = I('a', [1, 2])[m](thrower('cb')); N(); N(); R(); h = I('a', [1, 2], {rt: thrower('inner')})[m](thrower('cb')); N(); N(); h = I('a', [1, 2], {returnIs: 5})[m](thrower('cb')); N(); N();
  h = I('a', [1, 2, 3])[m](function (x) { N(); R(); return [x]; }); N(); N(); h = I('a', [1, 2, 3])[m](function () { h.next(); }); N(); N();
  h = I('a', [1, 2, 3])[m](function (x) { if (x === 2) throw 'second'; return [x]; }); N(); N(); N();
});"#,
    r#"var h; function N() { T(function () { return h.next(); }); } function R() { T(function () { return h.return(); }); } function both() { N(); R(); return {}; } function same(x) { return x; }
print('- called while the source is at work'); h = I('a', [1, 2, 3], {nx: function (i) { both(); return {done: i > 1, value: i}; }}).map(same); N(); N(); N(); N();
print('- called while it closes'); h = I('a', [1, 2, 3], {rt: both}).map(same); R(); R(); h = I('a', [1, 2, 3], {rt: both}).map(same); N(); R(); R(); h = I('a', [1, 2, 3], {rt: both}).take(1); N(); N(); N(); h = I('a', [1, 2, 3], {rt: both}).map(thrower('cb')); N(); N();
print('- in flatMap'); h = I('a', [1, 2]).flatMap(function () { return I('b', [1, 2], {rt: both}); }); N(); R(); N(); h = I('a', [1, 2], {rt: both}).flatMap(function () { return I('b', [1, 2]); }); N(); R(); N(); h = I('a', [1, 2]).flatMap(function () { return I('b', [1], {nx: function (i) { both(); return {done: i > 0, value: i}; }}); }); N(); N(); N();
print('- the prototype as this'); var HP = Object.getPrototypeOf(h); [undefined, null, 5, 's', {}, Iterator.prototype, HP, [1].values(), Iterator.from({})].forEach(function (v) { T(function () { return HP.next.call(v); }); T(function () { return HP.return.call(v); }); });"#,
    r#"var h; function N() { T(function () { return h.next(); }); } function R() { T(function () { return h.return(); }); } function same(x) { return x; }
print('- take'); T(function () { return I('a', [1, 2, 3]).take(2.9).toArray(); }); h = I('a', [1, 2, 3]).take(0); N(); N(); R(); h = I('a', [1, 2, 3]).take(0); R(); N(); h = I('a', [1, 2, 3], {rt: thrower('rt')}).take(1); N(); N(); N(); h = I('a', [1, 2, 3], {rt: function () { return 5; }}).take(1); N(); N(); N(); h = I('a', [1, 2, 3]).take(1); N(); R(); N(); h = I('a', [1]).take(1); N(); N(); R(); h = I('a', [1]).take(5); N(); N(); R(); h = I('a', [1, 2, 3]).take(Infinity); N(); R();
print('- drop'); h = I('a', [1, 2, 3]).drop(5); N(); N(); R(); h = I('a', [1, 2, 3]).drop(Infinity); N(); N(); h = I('a', [1, 2, 3]).drop(0); N(); h = I('a', [1, 2, 3]).drop(3); N(); N(); h = I('a', [1, 2, 3], {nx: function (i) { if (i) throw 'nx'; return {value: i}; }}).drop(3); N(); N(); h = I('a', [1, 2, 3], {nx: function (i) { return i === 1 ? 5 : {value: i}; }}).drop(3); N(); N(); h = I('a', [1, 2, 3]).drop(1); R(); N(); T(function () { return I('a', [1, 2, 3]).drop(Math.pow(2, 53)).next(); });
print('- the limit'); T(function () { return I('a', [1, 2, 3]).take({valueOf: function () { L.push('valueOf'); return 1; }}).toArray(); }); T(function () { return I('a', [1]).take({[Symbol.toPrimitive]: function (hint) { L.push(hint); return 's'; }}); });
[[], [-3], [2], null, '', ' 1 ', '0x2', 'long'.repeat(40), {toString: function () { return '-3'; }, valueOf: null}, -1e21, -0, 0.9, -1.5, false, new Error('m'), Object.create(null), [].values(), I('z', []), Math.max].forEach(function (v) { T(function () { return I('a', [1, 2]).take(v).toArray(); }); T(function () { return I('a', [1, 2]).drop(v).toArray(); }); });"#,
    r#"function same(x) { return x; } var h; function N() { T(function () { return h.next(); }); } function R() { T(function () { return h.return(); }); }
T(function () { return I('a', [1, 2, 3, 4, 5, 6]).filter(function (x) { return x % 2; }).map(function (x) { return x * x; }).drop(1).take(1).toArray(); });
h = I('a', [1, 2, 3]).map(same).filter(function () { return true; }).take(5); N(); R(); N(); h = I('a', [1, 2, 3], {rt: thrower('rt')}).map(same).filter(same).flatMap(function (x) { return [x]; }).drop(0); N(); R(); N(); h = I('a', [1, 2, 3], {rt: thrower('rt')}).map(same).filter(thrower('cb')).take(3); N(); N();
T(function () { for (var v of I('a', [1, 2, 3]).map(same)) { L.push('body' + v); if (v === 2) break; } }); T(function () { for (var v of I('a', [1, 2, 3]).map(same)) throw 'body'; }); T(function () { return [...I('a', [1, 2]).map(same), ...I('b', [3]).take(1)]; }); T(function () { var [x] = I('a', [1, 2]).map(same); return x; }); T(function () { return Array.from(I('a', [1, 2]).map(same), same); });
T(function () { var n = 0, all = {next: function () { return {done: false, value: n++}; }}; return Iterator.from(all).filter(function (x) { return x % 3 === 0; }).map(function (x) { return x * x; }).drop(5).take(4).toArray(); });
T(function () { var s = Array.from({length: 1000}, function (_, i) { return i; }).values().map(function (x) { return {x: x}; }).filter(function (o) { return o.x % 2; }).flatMap(function (o) { return [o.x, String(o.x)]; }); return s.reduce(function (n, x) { return n + (typeof x === 'string' ? x.length : x); }, 0); });
T(function () { var it = [1].values(); for (var i = 0; i < 500; i++) it = it.map(function (x) { return x + 1; }); return it.next(); });
T(function () { Object.defineProperty(Object.prototype, 'value', {set: function () { L.push('setter'); }, configurable: true}); var r = [1].values().map(same).next(); delete Object.prototype.value; return r; });
T(function () { var it = I('a', [1, 2]), h = it.map(same); Object.defineProperty(it, 'next', {value: thrower('replaced')}); return h.next(); }); T(function () { var a = [1, 2, 3], h = a.values().map(same); h.next(); a.length = 1; return h.next(); });
T(function () { var h = [1, 2, 3].values(), a = h.map(same), b = h.map(same); return [a.next().value, b.next().value, a.next().value, b.next().done, a.next().done]; }); T(function () { return [5, 6].values().map(function (x) { return arguments.length; }).toArray(); }); T(function () { var it = I('a', [1]); return [it.map(same) === it.map(same), it.map(same)[Symbol.iterator]() === it]; });"#,
];

/// `flatMap`: what the function may return, and the order in which the two iterators close.
const FLAT: &[&str] = &[
    r#"function flat(v, o) { var h = I('a', [1, 2], o).flatMap(function () { return v; }); for (var i = 0; i < 3; i++) T(function () { return h.next(); }); T(function () { return h.return(); }); }
['str', new String('xy'), 5, true, null, undefined, Symbol('q'), {}, [7], [], [[1, 2]], [1, 2].values()].forEach(function (v) { flat(v); });
function done() { return {done: true}; }
[{next: done}, {[Symbol.iterator]: null, next: done}, {[Symbol.iterator]: undefined, next: done}, {[Symbol.iterator]: 5}, {[Symbol.iterator]: 's'}, {[Symbol.iterator]: {}}, {[Symbol.iterator]: function () { return 5; }}, {[Symbol.iterator]: function () {}}, {[Symbol.iterator]: thrower('iterator')}, {get [Symbol.iterator]() { throw 'get iterator'; }}, {get next() { throw 'get next'; }}, {next: 5}, {next: function () { return 5; }}, {[Symbol.iterator]: function () { L.push(arguments.length); return [8][Symbol.iterator](); }}].forEach(function (v) { flat(v); });
flat(5, {rt: thrower('a.rt')}); flat(5, {returnIs: 5}); flat(Object.create(null)); flat(Math.max); flat(Object.assign(function () {}, {next: done})); flat(new Own()); function Own() { this.next = done; }"#,
    r#"var h; function N() { T(function () { return h.next(); }); } function R() { T(function () { return h.return(); }); }
[{}, {rt: thrower('b.rt')}, {rt: function () { return 5; }}, {no: 1}, {returnIs: 5}].forEach(function (b) { [{}, {rt: thrower('a.rt')}, {rt: function () { return 5; }}, {no: 1}, {returnIs: 5}].forEach(function (a) { h = I('a', [1, 2], a).flatMap(function () { return I('b', [1, 2], b); }); N(); R(); N(); }); });
[{nx: thrower('b.nx')}, {nx: function () { return 5; }}, {nextIs: 5}, {nx: function () { return {get done() { throw 'b.done'; }}; }}, {nx: function () { return {get value() { throw 'b.value'; }}; }}].forEach(function (b) { [{}, {rt: thrower('a.rt')}].forEach(function (a) { h = I('a', [1, 2], a).flatMap(function () { return I('b', [1, 2], b); }); N(); N(); R(); }); });
h = I('a', [1, 2, 3]).flatMap(function (x) { return x === 2 ? [] : I('b' + x, [x, -x]); }); for (var i = 0; i < 6; i++) N(); h = I('a', [1, 2]).flatMap(function (x) { return [x]; }); N(); R(); N(); h = I('a', [1]).flatMap(function (x) { return I('b', []); }); N(); N();
T(function () { return [[1, [2]], [[3]]].values().flatMap(function (x) { return x; }).toArray(); }); T(function () { return [1, 2, 3].values().flatMap(function (x) { return [1, 2, 3].values().take(x).flatMap(function (y) { return [x * y]; }); }).toArray(); });"#,
];

/// `Iterator.from`, and what it puts around an iterator from elsewhere.
const FROM: &[&str] = &[
    r#"[undefined, null, 5, true, 'ab', '', new String('cd'), Symbol('q'), {}, [], [1, 2], Math.max].forEach(function (v) { T(function () { var w = Iterator.from(v); return [Object.prototype.toString.call(w), typeof w.next, typeof w.next === 'function' ? Array.isArray(w.toArray()) : 0]; }); }); T(function () { return Iterator.from(); });
T(function () { return Iterator.from('a😀').toArray(); }); T(function () { return Iterator.from([1, 2]).toArray(); }); T(function () { return Object.getPrototypeOf(Iterator.from({})) === Iterator.prototype; });
function done() { return {done: true}; }
[5, 's', {}, [1], Symbol('z'), null, undefined, function () { return 5; }, function () { return 's'; }, function () { return null; }, function () {}, thrower('call'), function () { L.push(arguments.length); return {next: 5}; }, function () { return {next: done}; }].forEach(function (f) { T(function () { return Iterator.from({[Symbol.iterator]: f, next: done}).next(); }); });
T(function () { return Iterator.from({get [Symbol.iterator]() { throw 'get'; }}); }); T(function () { return Iterator.from({get next() { throw 'get next'; }}); }); T(function () { class Foo {} var f = new Foo(); f[Symbol.iterator] = 5; return Iterator.from(f); });
function strict(f) { Object.defineProperty(String.prototype, Symbol.iterator, {get: function () { 'use strict'; L.push(typeof this); return f; }, configurable: true}); } strict(function () { 'use strict'; L.push(typeof this); return [1].values(); }); T(function () { return Iterator.from('q').next(); }); T(function () { return Iterator.from(Object('q')).next(); }); strict(null); T(function () { return Iterator.from('q'); }); T(function () { return Iterator.from(Object('q')).next(); });"#,
    r#"var a = [1].values(), x = I('a', [1, 2]), y = I('b', [1, 2], {own: false}); T(function () { return [Iterator.from(a) === a, Iterator.from(x) === x, Iterator.from(y) === y]; }); T(function () { var h = a.map(C); return Iterator.from(h) === h; }); T(function () { var w = Iterator.from({}); return [Iterator.from(w) === w]; });
T(function () { class A { next() { return {done: true}; } } Object.setPrototypeOf(A.prototype, Iterator.prototype); var q = new A(); return Iterator.from(q) === q; }); T(function () { var p = Object.create(Iterator.prototype), got = {next: C}; p[Symbol.iterator] = function () { return got; }; return [Iterator.from(p) === p, Iterator.from(p) === got]; }); T(function () { return Iterator.from(Iterator.prototype) === Iterator.prototype; });
var w = Iterator.from(y); T(function () { return w.next(1, 2); }); T(function () { return w.return(7); }); T(function () { return w.next(); }); T(function () { return w.next(); });
[{nx: function () { return 5; }, rt: function () { return 6; }}, {nx: thrower('nx'), rt: thrower('rt')}, {nx: function () {}, rt: function () {}}, {nextIs: 5, returnIs: 5}, {nextIs: null, returnIs: null}, {nextIs: undefined, returnIs: undefined}, {nextIs: 's', returnIs: 's'}, {nextIs: {}, returnIs: {}}, {no: 1}].forEach(function (o) { o.own = false; T(function () { w = Iterator.from(I('d', [1], o)); }); T(function () { return w.next(); }); T(function () { return w.return(); }); T(function () { return w.next(); }); });
var WP = Object.getPrototypeOf(w); [undefined, null, 5, 's', {}, Iterator.prototype, WP, [1].values(), [1].values().map(C)].forEach(function (v) { T(function () { return WP.next.call(v); }); T(function () { return WP.return.call(v); }); });
T(function () { return Iterator.from(I('e', [1, 2, 3], {own: false})).map(function (v) { return v * 2; }).toArray(); }); T(function () { for (var v of Iterator.from(I('f', [1, 2], {own: false}))) break; return v; }); T(function () { var o = {next: function () { return {done: this === o, value: 1}; }}; return Iterator.from(o).next(); });"#,
];

/// `Iterator.concat`, which closes an iterator that failed as nothing else does.
const CONCAT: &[&str] = &[
    r#"T(function () { return Iterator.concat(); }); T(function () { return Iterator.concat().next(); }); T(function () { return Iterator.concat().return(); });
[undefined, null, 5, 's', Symbol('q'), {}, {[Symbol.iterator]: 5}, {[Symbol.iterator]: null}, {next: function () {}}, Object.create(null), Math.max, {get [Symbol.iterator]() { throw 'get'; }}].forEach(function (v) { T(function () { return Iterator.concat(v); }); T(function () { return Iterator.concat(I2('a', [1]), v); }); T(function () { return Iterator.concat(v, I2('a', [1])); }); });
function I2(n, values, o) { var u = I(n, values, o), me = {get [Symbol.iterator]() { L.push(n + '.iterator'); return function () { L.push(n + '.iterator()' + arguments.length + (this === me)); return u; }; }}; return me; }
var c; function N() { T(function () { return c.next(7); }); } function R() { T(function () { return c.return(5); }); }
print('- to the end'); T(function () { c = Iterator.concat(I2('a', [1, 2]), I2('b', []), I2('c', [3])); return c; }); for (var i = 0; i < 6; i++) N(); R();
print('- return'); c = Iterator.concat(I2('a', [1, 2]), I2('b', [3])); R(); N(); R(); c = Iterator.concat(I2('a', [1, 2]), I2('b', [3])); N(); R(); N(); c = Iterator.concat([1], I2('b', [2, 3])); N(); R(); N(); c = Iterator.concat([1], I2('b', [2, 3])); N(); N(); R(); R(); N();
print('- return fails'); [{rt: thrower('rt')}, {rt: function () { return 5; }}, {rt: function () {}}, {no: 1}, {returnIs: 5}, {returnIs: null}].forEach(function (o) { c = Iterator.concat(I2('a', [1, 2], o), [3]); N(); R(); N(); });"#,
    r#"var c; function N() { T(function () { return c.next(7); }); } function R() { T(function () { return c.return(5); }); } function of(it) { return {[Symbol.iterator]: function () { return it; }}; }
print('- next fails, and it is closed'); [{nx: thrower('nx')}, {nx: function () { return 5; }}, {nextIs: 5}, {nextIs: undefined}, {nx: function () { return {get done() { throw 'done'; }}; }}, {nx: function () { return {get value() { throw 'value'; }}; }}].forEach(function (fails) { [{}, {rt: thrower('rt')}, {rt: function () { return 5; }}, {returnIs: 5}, {returnIs: null}, {no: 1}].forEach(function (closes) { c = Iterator.concat(of(I('a', [], Object.assign({}, fails, closes))), [3]); N(); N(); R(); }); });
print('- the iterator is none'); [5, 's', null, undefined, Symbol('k'), true, {get next() { throw 'get next'; }, get return() { L.push('return'); }}].forEach(function (v) { c = Iterator.concat(of(v), [3]); N(); N(); }); c = Iterator.concat({[Symbol.iterator]: thrower('call')}, [3]); N(); N();
print('- called while at work'); function both() { N(); R(); return {}; } c = Iterator.concat({[Symbol.iterator]: function () { both(); return I('a', [1]); }}); N(); N(); N(); c = Iterator.concat(of(I('a', [1], {rt: both}))); N(); R(); N(); c = Iterator.concat(of(I('a', [1], {nx: function (i) { both(); return {value: i, done: i > 1}; }}))); N(); N(); N(); N();
print('- of other things'); T(function () { return Iterator.concat([1, 2], new String('ab'), {0: 1, length: 1, [Symbol.iterator]: Array.prototype.values}, [5].values(), Iterator.concat([6], [7]), [8, 9].values().map(C)).toArray(); }); T(function () { var a = [1, 2]; return Iterator.concat(a, a, a).toArray(); }); T(function () { var all = []; for (var i = 0; i < 300; i++) all.push([i, -i]); return Iterator.concat(...all).reduce(function (n, x) { return n + Math.abs(x); }); });
T(function () { var a = [1], c = Iterator.concat(a); a[Symbol.iterator] = thrower('replaced'); a.push(2); return c.toArray(); }); T(function () { Object.defineProperty(Array.prototype, 0, {set: function () { L.push('setter'); }, configurable: true}); var r = Iterator.concat([1]).next(); delete Array.prototype[0]; return r; });"#,
];

/// `Math.sumPrecise`: the edges of every rounding, its errors, and sums of random numbers by a generator with fixed seeds.
const SUM: &[&str] = &[
    r#"var S = Math.sumPrecise; function Z(list) { return Object.is(S(list), -0) ? '-0' : S(list); } print(S.name, S.length, 'prototype' in S);
[[], [-0], [-0, -0], [-0, 0], [0], [1, -1], [-0, 1, -1], [-0, -1, 1], [1e20, 0.1, -1e20], [1e308, 1e308, 0.1, 0.1, 1e30, 0.1, -1e30, -1e308, -1e308], [1e308, 1e308], [-1e308, -1e308], [Infinity, -Infinity], [Infinity, 1], [-Infinity, -Infinity], [Infinity, 1e308, 1e308], [NaN], [NaN, Infinity], [Infinity, NaN, -Infinity], [0.1, 0.2], [0.1, 0.2, 0.3], [1, 1e100, 1, -1e100], [5e-324, 5e-324], [5e-324, -5e-324], [Math.pow(2, -1022), -5e-324], [Math.pow(2, -1023), Math.pow(2, -1023)]].forEach(function (list) { T(function () { return Z(list); }); });
var M = Number.MAX_VALUE, p = function (e) { return Math.pow(2, e); }; [[M, p(970)], [M, p(969)], [M, p(970), -5e-324], [M, p(969), p(969)], [M, p(969), p(968)], [-M, -p(970)], [-M, -p(970), 5e-324], [M, M, -M], [M, M, -M, -M], [M, 1, -M], [p(53), 1], [p(53), 1, p(-60)], [p(53), 1, -p(-60)], [p(53) + 2, 1], [p(53) + 2, 1, -p(-1074)], [-p(53), -1], [-p(53), -1, -p(-1074)], [p(1023), p(1023), -p(1023), 1], [1, p(-53)], [1, p(-53), p(-1074)], [1, p(-52), p(-53)]].forEach(function (list) { T(function () { return Z(list); }); });
T(function () { var a = []; for (var i = 0; i < 3000; i++) a.push(0.1); return S(a); }); T(function () { var a = []; for (var i = 1; i < 2000; i++) a.push(1 / i, -1 / (i + 1)); return S(a); });"#,
    r#"var S = Math.sumPrecise; T(function () { return S(); });
[undefined, null, 5, true, Symbol('d'), {}, '', '12', 'x', [].map, {length: 1}, Object.create(null), new Error('x'), Object(5), I('a', [1]), Math].forEach(function (v) { T(function () { return S(v); }); });
[5, 's', {}, null, undefined, function () { return 5; }, function () { return 'str'; }, function () { return null; }, function () {}, thrower('call'), function () { L.push(arguments.length); return [1].values(); }].forEach(function (f) { T(function () { return S({[Symbol.iterator]: f}); }); }); T(function () { return S({get [Symbol.iterator]() { throw 'get'; }}); }); T(function () { return S({[Symbol.iterator]: function () { return {get next() { throw 'get next'; }, get return() { L.push('return'); }}; }}); });
T(function () { return S(I('a', [1, 2])); }); ['2', undefined, null, {valueOf: thrower('valueOf')}, Object(1), true, Symbol('q'), C, []].forEach(function (v) { T(function () { return S(I('a', [1, v, 3])); }); T(function () { return S([v]); }); }); T(function () { return S([1, , 2]); }); T(function () { return S(I('a', [NaN, '2', 3])); }); T(function () { return S(I('a', [Infinity, -Infinity, 3])); });
[{rt: thrower('rt')}, {returnIs: 5}, {returnIs: null}, {no: 1}, {rt: function () { return 5; }}].forEach(function (o) { T(function () { return S(I('a', ['x'], o)); }); }); [{nx: thrower('nx')}, {nx: function () { return 5; }}, {nx: function () { return {get done() { throw 'done'; }}; }}, {nx: function () { return {get value() { throw 'value'; }}; }}].forEach(function (o) { T(function () { return S(I('a', [1], o)); }); });
[5, undefined, {}].forEach(function (next) { try { S(I('a', [1], {nextIs: next})); } catch (e) { print(e.name, e instanceof TypeError, flush()); } }); T(function () { return S([1, 2].values().map(function (x) { return x / 10; })); });
Object.defineProperty(Number.prototype, Symbol.iterator, {get: function () { 'use strict'; L.push(typeof this); return function () { 'use strict'; L.push(typeof this); return [1, 2].values(); }; }, configurable: true}); T(function () { return S(5); });"#,
    r#"var x = 1; function next() { x = Math.imul(x ^ x >>> 15, 0x2c1b3c6d) + 0x9e3779b9 | 0; return (x ^ x >>> 13) >>> 0; }
function number(from, range) { var m = next() * 2097152 + (next() >>> 11); if (next() % 4 === 0) m = next() % 8; return (next() % 2 ? -1 : 1) * m * Math.pow(2, from + next() % range); }
var out = []; for (var i = 0; i < 150; i++) { var list = [], n = 2 + next() % 12; for (var k = 0; k < n; k++) { list.push(number(-10, 20)); if (next() % 3 === 0) list.push(-list[next() % list.length]); } if (next() % 3 === 0) { var s = Math.sumPrecise(list); if (Number.isFinite(s)) list.push(-s); } out.push(Math.sumPrecise(list)); } print(out.join('\n'));"#,
    r#"var x = 2; function next() { x = Math.imul(x ^ x >>> 15, 0x2c1b3c6d) + 0x9e3779b9 | 0; return (x ^ x >>> 13) >>> 0; }
function number(from, range) { var m = next() * 2097152 + (next() >>> 11); if (next() % 4 === 0) m = next() % 8; return (next() % 2 ? -1 : 1) * m * Math.pow(2, from + next() % range); }
var out = []; for (var i = 0; i < 150; i++) { var list = [], n = 2 + next() % 12; for (var k = 0; k < n; k++) { list.push(number(-60, 120)); if (next() % 3 === 0) list.push(-list[next() % list.length]); } if (next() % 3 === 0) { var s = Math.sumPrecise(list); if (Number.isFinite(s)) list.push(-s); } out.push(Math.sumPrecise(list)); } print(out.join('\n'));"#,
    r#"var x = 3; function next() { x = Math.imul(x ^ x >>> 15, 0x2c1b3c6d) + 0x9e3779b9 | 0; return (x ^ x >>> 13) >>> 0; }
function number(from, range) { var m = next() * 2097152 + (next() >>> 11); if (next() % 4 === 0) m = next() % 8; return (next() % 2 ? -1 : 1) * m * Math.pow(2, from + next() % range); }
var out = []; for (var i = 0; i < 150; i++) { var list = [], n = 2 + next() % 12; for (var k = 0; k < n; k++) { list.push(number(-1074, 60)); if (next() % 3 === 0) list.push(-list[next() % list.length]); } if (next() % 3 === 0) { var s = Math.sumPrecise(list); if (Number.isFinite(s)) list.push(-s); } out.push(Math.sumPrecise(list)); } print(out.join('\n'));"#,
    r#"var x = 4; function next() { x = Math.imul(x ^ x >>> 15, 0x2c1b3c6d) + 0x9e3779b9 | 0; return (x ^ x >>> 13) >>> 0; }
function number(from, range) { var m = next() * 2097152 + (next() >>> 11); if (next() % 4 === 0) m = next() % 8; return (next() % 2 ? -1 : 1) * m * Math.pow(2, from + next() % range); }
var out = []; for (var i = 0; i < 150; i++) { var list = [], n = 2 + next() % 12; for (var k = 0; k < n; k++) { list.push(number(-1074, 2000)); if (next() % 3 === 0) list.push(-list[next() % list.length]); } if (next() % 3 === 0) { var s = Math.sumPrecise(list); if (Number.isFinite(s)) list.push(-s); } out.push(Math.sumPrecise(list)); } print(out.join('\n'));"#,
    r#"var x = 5; function next() { x = Math.imul(x ^ x >>> 15, 0x2c1b3c6d) + 0x9e3779b9 | 0; return (x ^ x >>> 13) >>> 0; }
function number(from, range) { var m = next() * 2097152 + (next() >>> 11); if (next() % 4 === 0) m = next() % 8; return (next() % 2 ? -1 : 1) * m * Math.pow(2, from + next() % range); }
var out = []; for (var i = 0; i < 150; i++) { var list = [], n = 2 + next() % 12; for (var k = 0; k < n; k++) { list.push(number(880, 91)); if (next() % 3 === 0) list.push(-list[next() % list.length]); } if (next() % 3 === 0) { var s = Math.sumPrecise(list); if (Number.isFinite(s)) list.push(-s); } out.push(Math.sumPrecise(list)); } print(out.join('\n'));"#,
    r#"var x = 6; function next() { x = Math.imul(x ^ x >>> 15, 0x2c1b3c6d) + 0x9e3779b9 | 0; return (x ^ x >>> 13) >>> 0; }
function number(from, range) { var m = next() * 2097152 + (next() >>> 11); if (next() % 4 === 0) m = next() % 8; return (next() % 2 ? -1 : 1) * m * Math.pow(2, from + next() % range); }
var out = []; for (var i = 0; i < 150; i++) { var list = [], n = 2 + next() % 12; for (var k = 0; k < n; k++) { list.push(number(900, 71)); if (next() % 3 === 0) list.push(-list[next() % list.length]); } if (next() % 3 === 0) { var s = Math.sumPrecise(list); if (Number.isFinite(s)) list.push(-s); } out.push(Math.sumPrecise(list)); } print(out.join('\n'));"#,
    r#"var x = 7; function next() { x = Math.imul(x ^ x >>> 15, 0x2c1b3c6d) + 0x9e3779b9 | 0; return (x ^ x >>> 13) >>> 0; }
function number(from, range) { var m = next() * 2097152 + (next() >>> 11); if (next() % 4 === 0) m = next() % 8; return (next() % 2 ? -1 : 1) * m * Math.pow(2, from + next() % range); }
var out = []; for (var i = 0; i < 150; i++) { var list = [], n = 2 + next() % 12; for (var k = 0; k < n; k++) { list.push(number(-30, 3)); if (next() % 3 === 0) list.push(-list[next() % list.length]); } if (next() % 3 === 0) { var s = Math.sumPrecise(list); if (Number.isFinite(s)) list.push(-s); } out.push(Math.sumPrecise(list)); } print(out.join('\n'));"#,
    r#"var x = 8; function next() { x = Math.imul(x ^ x >>> 15, 0x2c1b3c6d) + 0x9e3779b9 | 0; return (x ^ x >>> 13) >>> 0; }
function number(from, range) { var m = next() * 2097152 + (next() >>> 11); if (next() % 4 === 0) m = next() % 8; return (next() % 2 ? -1 : 1) * m * Math.pow(2, from + next() % range); }
var out = []; for (var i = 0; i < 150; i++) { var list = [], n = 2 + next() % 12; for (var k = 0; k < n; k++) { list.push(number(-1074, 5)); if (next() % 3 === 0) list.push(-list[next() % list.length]); } if (next() % 3 === 0) { var s = Math.sumPrecise(list); if (Number.isFinite(s)) list.push(-s); } out.push(Math.sumPrecise(list)); } print(out.join('\n'));"#,
];

fn check(list: &str, programs: &[&str]) {
    as_chrome(list, programs.iter().map(|p| format!("{PRELUDE}{p}")).collect());
}

#[test]
fn the_objects_are_chromes() {
    check("ITERATOR_SHAPE", SHAPE);
}

#[test]
fn the_setters_answer_as_chromes_do() {
    check("ITERATOR_SETTERS", SETTERS);
}

#[test]
fn methods_that_run_at_once_answer_as_chromes_do() {
    check("ITERATOR_NOW", NOW);
}

#[test]
fn lazy_methods_answer_as_chromes_do() {
    check("ITERATOR_LAZY", LAZY);
}

#[test]
fn flat_map_answers_as_chromes_does() {
    check("ITERATOR_FLAT", FLAT);
}

#[test]
fn iterator_from_answers_as_chromes_does() {
    check("ITERATOR_FROM", FROM);
}

#[test]
fn iterator_concat_answers_as_chromes_does() {
    check("ITERATOR_CONCAT", CONCAT);
}

#[test]
fn sum_precise_answers_as_chromes_does() {
    check("SUM_PRECISE", SUM);
}

#[test]
fn what_quotes_the_source_stops_the_program() {
    must_stop(MUST_STOP);
}
