//! `Map`: its lists.
use super::*;

/// The constructor, the prototype and the iterators' prototype.
const MAP_SHAPE: &[&str] = &[
    "print(Map.name, Map.length, a(globalThis, 'Map'), Reflect.ownKeys(Map).map(String).join(), a(Map, 'groupBy'), Map.groupBy.length, a(Map, Symbol.species), w(Map, 'prototype')); Reflect.ownKeys(Map.prototype).forEach(k => { var d = Object.getOwnPropertyDescriptor(Map.prototype, k), f = d.value || d.get; print(String(k), w(Map.prototype, k), typeof f, typeof f === 'function' ? f.name + '|' + f.length + '|' + ('prototype' in f) : f); }); print(Map.prototype.entries === Map.prototype[Symbol.iterator], Object.getPrototypeOf(Map.prototype) === Object.prototype, Object.getPrototypeOf(Map) === Function.prototype, Object.prototype.toString.call(new Map()), Reflect.ownKeys(new Map([[1, 2]])).length);",
    "var x = new Map().keys(), P = Object.getPrototypeOf(x); print(Reflect.ownKeys(P).map(String).join(), a(P, 'next'), P.next.length, a(P, Symbol.toStringTag), Object.getPrototypeOf(P) === Object.getPrototypeOf(Object.getPrototypeOf([].keys())), '' + x, Reflect.ownKeys(x).length, x[Symbol.iterator]() === x); print(Object.getPrototypeOf(new Map().values()) === P, Object.getPrototypeOf(new Map().entries()) === P, Object.getPrototypeOf(new Set().values()) === P); t(() => Map[Symbol.species] === Map); t(() => Object.getOwnPropertyDescriptor(Map, Symbol.species).get.call(5));",
    "var kind = f => { try { print(f()); } catch (e) { print(e.name); } }; kind(() => new Map.prototype.get()); kind(() => { 'use strict'; new Map().size = 5; }); kind(() => { var m = new Map(); m.size = 5; return m.size; }); print(typeof Map, delete Map.prototype.get, 'get' in Map.prototype); globalThis.Map = 5; print(Map); delete globalThis.Map; print(typeof Map);",
];

#[test]
fn map_looks_as_it_does_in_chrome() {
    as_chrome("MAP_SHAPE", showing(MAP_SHAPE));
}

/// The order of the entries, and what an iterator meets when the map changes under way.
const MAP_ORDER: &[&str] = &[
    "var m = new Map([[1, 'a'], [2, 'b'], [3, 'c']]), out = []; m.forEach((v, k) => { out.push(k + v); if (k === 1 && out.length < 3) { m.delete(1); m.set(1, 'again'); } if (k === 2) m.delete(3); if (k === 1 && out.length < 6) m.set('n' + out.length, 0); }); print(out.join()); print([...m.keys()].join()); m.set(2, 'new'); print(q([...m]));",
    // An iterator goes on after the map was cleared and filled again, and never after it said it was done.
    "var m = new Map([[1, 1], [2, 2]]), i = m.keys(); print(i.next().value); m.clear(); m.set(9, 9); m.set(8, 8); print(q(i.next()), q(i.next()), q(i.next())); m.set(7, 7); print(q(i.next()));",
    "var m = new Map([[1, 1]]), i = m[Symbol.iterator](), j = m[Symbol.iterator](); i.next(); m.clear(); m.set(1, 2); m.clear(); m.set(3, 4); print(q(i.next()), q(j.next())); m.clear(); m.clear(); print(q(i.next())); m.set(5, 5); print(q(i.next()), q(j.next()));",
    // Growing and shrinking under an iterator, with entries deleted before and after it.
    "var m = new Map(), i = m.keys(), k; for (k = 0; k < 40; k++) m.set(k, k); print(i.next().value, i.next().value); for (k = 0; k < 30; k++) m.delete(k); print(i.next().value, i.next().value); for (k = 40; k < 300; k++) m.set(k, k); print(i.next().value); for (k = 0; k < 290; k++) m.delete(k); print(i.next().value); m.delete(291); m.set(291, 'back'); print([...i].join()); m.clear(); print(q(i.next()));",
    // Several iterators at different places, while entries go and come back.
    "var m = new Map(), its = [], k, seen = []; for (k = 0; k < 20; k++) { m.set(k, k); if (k % 5 === 0) { var i = m.keys(); for (var s = 0; s < k; s++) i.next(); its.push(i); } } for (k = 0; k < 20; k += 2) m.delete(k); for (k = 20; k < 45; k++) m.set(k, k); for (k = 0; k < 20; k += 4) m.set(k, 'back'); for (k = 1; k < 45; k += 3) m.delete(k); its.forEach(i => print([...i].join()));",
    // The oldest entry leaves as a new one comes.
    "var m = new Map(), k = 0, gone = 0; for (; k < 20; k++) m.set('k' + k, k); for (; k < 200; k++) { var first = m.keys().next().value; m.delete(first); gone += first.length; m.set('k' + k, k); } print(m.size, gone, [...m.keys()].join());",
    // Cleared and changed inside forEach.
    "var m = new Map([[1, 1], [2, 2], [3, 3]]), out = []; m.forEach((v, k) => { out.push(k + '' + v); if (v === 'second') { m.clear(); m.set(6, 6); } else if (k === 1) { m.clear(); m.set(4, 4); m.set(1, 'second'); } }); print(out.join(), m.size); m.set(5, 5); out = []; m.forEach(function (v, k, x) { out.push(v, k, x === m, this === m); if (k < 8) m.set(k + 1, v); m.delete(k); }, m); print(out.join(), m.size);",
    "for (var p of new Map([['a', 1], ['b', 2]])) print(p[0], p[1]); var m = new Map([[1, 1], [2, 2], [3, 3]]), n = 0; for (var e of m) { if (n++ > 6) break; m.delete(e[0]); m.set(e[0], e[1] + 1); } print(n, q([...m])); print(q([...m.keys(), ...m.values()]), Math.max(...m.keys()));",
];

#[test]
fn the_entries_of_a_map_come_in_chromes_order() {
    as_chrome("MAP_ORDER", showing(MAP_ORDER));
}

/// Which keys are the same.
const MAP_KEYS: &[&str] = &[
    "var m = new Map(); m.set(-0, 'z'); print(1 / [...m.keys()][0], m.get(0), m.has(-0), m.size); m.set(NaN, 'n').set(0 / 0, 'n2'); print(m.size, m.get(NaN), m.get(-NaN), m.has(undefined)); m.set(0, 'zero'); print(m.size, m.get(-0), m.delete(-0), m.delete(0), m.delete(NaN), m.size);",
    "var m = new Map([[1, 'one'], ['1', 'text'], [true, 'yes'], [null, 'null'], [undefined, 'undefined'], [false, 'no'], ['', 'empty'], ['true', 'true text']]); print(m.size, m.get(1), m.get(1.0), m.get('1'), m.get(true), m.get(null), m.get(), m.get(false), m.get(''), m.get('true'), m.get(0), m.get('null'));",
    "var m = new Map(); m.set(2147483648, 'a').set(4294967296, 'b').set(1.5, 'c').set(-1, 'd').set(Math.pow(2, 53), 'e').set(Infinity, 'f').set(5e-324, 'g').set(-2147483648, 'h').set(0.1 + 0.2, 'i'); print(m.get(Math.pow(2, 31)), m.get(Math.pow(2, 32)), m.get(3 / 2), m.get(-1), m.get(9007199254740993), m.get(1 / 0), m.get(5e-324), m.get(-Math.pow(2, 31)), m.get(0.3), m.get(0.30000000000000004), m.get(2147483647 + 1), m.get(1.5 + 0.5 - 3)); var h = 0.5; m.set(h + h, 'whole'); print(m.get(1), m.size);",
    r#"var m = new Map([['ab', 1]]), a = 'a', long = 'x'; while (long.length < 300) long += long; m.set(long, 'long').set(long + 'y', 'longer'); print(m.get(a + 'b'), m.get('xab'.slice(1)), m.get(Object('ab')), m.get(long.slice(0, 200) + long.slice(200)), m.get((long + 'y').slice(0)), m.get(long.slice(1)), m.get('\u00e9'), m.set('\u00e9', 2).get('\xe9'), m.get('e\u0301'), m.set('\ud800', 3).get('\ud800'), m.get('\ufffd'));"#,
    "var s1 = Symbol('q'), s2 = Symbol('q'), m = new Map([[s1, 1], [s2, 2], [Symbol.for('q'), 3], [Symbol.iterator, 4]]); print(m.get(s1), m.get(s2), m.get(Symbol.for('q')), m.get(Symbol.iterator), m.get(Symbol('q')), m.has('q'), m.has('Symbol(q)')); print([...m.keys()].map(String).join());",
    // Objects of every kind, many of them, and none kept by the program but in the map.
    "var m = new Map(), f = function () {}, o = {}, l = [], e = new Error('x'); [f, o, l, e, Math, Map, m, Object(1), print, globalThis].forEach((k, i) => m.set(k, i)); print([f, o, l, e, Math, Map, m, print, globalThis, {}, [], Object(1)].map(k => m.get(k)).join()); var n = new Map(), all = []; for (var i = 0; i < 100; i++) { var k = {i: i}; n.set(k, k); if (i % 10 === 0) all.push(k); } print(all.every(k => n.get(k) === k), [...n].every(e => e[0] === e[1]), [...n.keys()].reduce((s, k) => s + k.i, 0)); all.forEach(k => n.delete(k)); print(n.size, n.has(all[3]));",
];

#[test]
fn keys_are_the_same_as_in_chrome() {
    as_chrome("MAP_KEYS", showing(MAP_KEYS));
}

/// The constructor, subclasses, and the methods in ordinary use.
const MAP_MAKING: &[&str] = &[
    "var log = []; class M extends Map { set(k, v) { log.push('set ' + k); return super.set(k, v); } } var m = new M([[1, 2], [3, 4]]); print(m.size, log.join(), m instanceof Map, m instanceof M, m.constructor === M, Object.prototype.toString.call(m)); var e = { get 0() { log.push('0'); return 'k'; }, get 1() { log.push('1'); return 'v'; } }; log = []; print(new Map([e]).get('k'), log.join()); print(q(Object.assign(new Map([[1, 2]]), {x: 1})));",
    "var it = v => ({ [Symbol.iterator]() { return { next() { return { value: v, done: false }; }, return() { print('closed'); return {}; } }; } }); t(() => new Map(it(5))); t(() => { class T extends Map { set() { throw 'no'; } } return new T(it([1, 2])); }); t(() => new Map(it({get 0() { throw 'zero'; }}))); t(() => new Map(it({get 1() { throw 'one'; }}))); t(() => new Map({ [Symbol.iterator]() { return { next() { throw 'next'; }, return() { print('never'); } }; } })); t(() => new Map({ [Symbol.iterator]() { return { next() { return 5; }, return() { print('never'); } }; } }));",
    "var log = []; new Map({get [Symbol.iterator]() { log.push('iterator'); return () => ({get next() { log.push('next'); return () => ({done: true}); }}); }}); print(log.join()); log = []; class L extends Map { get set() { log.push('set'); return () => { log.push('called'); }; } } new L([[1, 1], [2, 2]]); new L(); new L(null); print(log.join()); t(() => new Map([[1]]).has(1)); t(() => new Map([[]]).has(undefined)); t(() => new Map(['ab'.split('')]).get('a')); t(() => new Map([Object('xy')]).get('x')); t(() => new Map([() => {}]).size); t(() => new Map(new Map([[1, 2]])).get(1)); t(() => new Map(new Set([[1, 2]]).values()).get(1)); t(() => q([...new Map(Object.entries({a: 1, b: 2}))]));",
    "var m = new Map([[1, 1]]); print(m.set(1, 2) === m, m.delete(1), m.delete(1), m.clear(), m.size, m.has(1), m.set().size, m.get(), m.has(undefined)); m.clear(); m.set(1, 2); t(() => m.forEach(function (v, k, x) { print(v, k, x === m, this, arguments.length); }, 'me')); m.forEach(function () { print(this === globalThis); }); m.forEach(function () { 'use strict'; print(this); }); print(q(m.entries().next()), q(m.values().next()), q(m[Symbol.iterator]().next())); t(() => m.forEach(() => { throw 'cb'; }));",
    "var m = new Map([[1, 2]]); print(m.getOrInsert(1, 9), m.getOrInsert(5, 9), m.getOrInsertComputed(6, k => { m.set(6, 'in between'); return k + 1; }), m.get(6), m.getOrInsertComputed(-0, k => 1 / k), m.getOrInsert(7), m.has(7), m.getOrInsert(-0, 'other')); print(q([...m])); t(() => new Map([[1, 'x']]).getOrInsertComputed(1, () => { print('never'); })); t(() => { var m = new Map(); return [m.getOrInsertComputed(1, () => { m.clear(); m.set(2, 2); return 'one'; }), [...m.keys()]]; }); t(() => { var m = new Map([[1, 1]]); return [m.getOrInsertComputed('k', () => { for (var i = 0; i < 30; i++) m.set(i, i); for (i = 0; i < 29; i++) m.delete(i); return 'made'; }), [...m.keys()]]; }); t(() => { var m = new Map(); try { m.getOrInsertComputed(1, () => { m.set(1, 'kept'); throw 'cb'; }); } catch (e) { return [e, m.get(1)]; } }); t(() => new Map().getOrInsertComputed(1, function () { 'use strict'; return [this, arguments.length]; }));",
    // What `new` is applied to says what the prototype is, the function what is made.
    "t(() => Map.prototype.get.call(Reflect.construct(Map, [], Array), 1)); t(() => { function f() {} f.prototype = null; return Object.getPrototypeOf(Reflect.construct(Map, [], f)) === Map.prototype; }); t(() => { class B extends Map { constructor() { super([[1, 2]]); this.set = 5; } } return new B().size; }); var old = Map.prototype.set, n = 0; Map.prototype.set = function (k, v) { n++; return old.call(this, k + 1, v); }; print([...new Map([[1, 2], [5, 6]]).keys()].join(), n, Map.groupBy([1], x => x).size, n); Map.prototype.set = old;",
];

#[test]
fn maps_answer_as_chrome_does() {
    as_chrome("MAP_MAKING", showing(MAP_MAKING));
}

/// What the constructor and the methods say when they refuse.
const MAP_REFUSED: &[&str] = &[
    "t(() => Map()); t(() => Map.call(new Map())); t(() => new Map(5)); t(() => new Map({})); t(() => new Map([5])); t(() => new Map(['ab'])); t(() => new Map([[1, 2], 3])); t(() => new Map([null])); t(() => new Map(true)); t(() => new Map(null).size); t(() => new Map(undefined).size); t(() => new Map(0)); t(() => new Map(Symbol('s'))); t(() => new Map({[Symbol.iterator]: 5})); t(() => new Map({[Symbol.iterator]() { return 5; }}));",
    "['get', 'set', 'has', 'delete', 'clear', 'entries', 'forEach', 'values', 'keys', 'getOrInsert', 'getOrInsertComputed'].forEach(k => { t(() => Map.prototype[k].call({})); t(() => Map.prototype[k].call(new Set())); t(() => Map.prototype[k].call(5)); t(() => Map.prototype[k].call(Map.prototype)); }); t(() => Map.prototype.size); t(() => Reflect.get(Map.prototype, 'size', 5)); t(() => Reflect.get(Map.prototype, 'size', new Set())); t(() => Reflect.get(Map.prototype, 'size', new Map([[1, 1]])));",
    "t(() => new Map().forEach()); t(() => new Map().forEach({})); t(() => new Map().forEach('s')); t(() => new Map().keys().next.call({})); t(() => new Map().keys().next.call(new Set().keys())); t(() => new Map().keys().next.call(undefined)); t(() => new Map().keys().next.call([].keys())); t(() => new Map().getOrInsertComputed(1)); t(() => new Map().getOrInsertComputed(1, 5)); t(() => new Map([[1, 'x']]).getOrInsertComputed(1, {}));",
    "var old = Map.prototype.set; Map.prototype.set = 5; t(() => new Map([[1, 2]])); t(() => new Map().size); t(() => new Map([])); Map.prototype.set = undefined; t(() => new Map([])); t(() => new Map(5)); Map.prototype.set = 'text'; t(() => new Map([])); Map.prototype.set = {}; t(() => new Map([])); delete Map.prototype.set; t(() => new Map([[1, 2]])); Map.prototype.set = old; t(() => { class C extends Map { get set() { return Symbol('y'); } } return new C([]); }); t(() => Reflect.construct(Map, [[[1, 2]]], Object)); t(() => { class D extends Map { get set() { throw 'getter'; } } return new D([]); });",
    // How a message names a collection without its prototype.
    "var g = Map.prototype.get; [new Set(), new Set().keys(), [].keys(), 'a'[Symbol.iterator](), new Map().entries()].forEach(v => t(() => g.call(Object.setPrototypeOf(v, null)))); t(() => Set.prototype.has.call(Object.setPrototypeOf(new Map(), null))); t(() => Set.prototype.has.call(Object.setPrototypeOf(new Map(), Object.prototype))); t(() => g.call(Object.create(new Map()))); t(() => g.call(new Set().values())); t(() => g.call('a'[Symbol.iterator]())); t(() => g.call(Object.create(new Map().keys()))); t(() => g.call(Object.create(Object.getPrototypeOf(Object.getPrototypeOf(new Map().keys()))))); t(() => { var i = new Map().keys(); Object.defineProperty(i, 'constructor', {value: Array}); return g.call(i); }); t(() => { var i = new Map().keys(); Object.defineProperty(i, Symbol.toStringTag, {value: 5}); return g.call(i); }); class A extends Map {} t(() => Set.prototype.has.call(new A())); t(() => Object.prototype.toString.call(Object.setPrototypeOf(new Map(), null)));",
];

#[test]
fn map_refuses_as_chrome_does() {
    as_chrome("MAP_REFUSED", showing(MAP_REFUSED));
}

/// `Map.groupBy`, and collections where the library goes through an iterable.
const MAP_GROUP_BY: &[&str] = &[
    "t(() => Map.groupBy()); t(() => Map.groupBy([1])); t(() => Map.groupBy(null, x => x)); t(() => Map.groupBy(5, x => x)); t(() => Map.groupBy([1], 5)); t(() => Map.groupBy([1], {})); t(() => q([...Map.groupBy([1, -0, 0, NaN, NaN, '1'], x => x)])); t(() => Map.groupBy.call(undefined, [1], x => x).size); t(() => Object.getPrototypeOf(Map.groupBy([], x => x)) === Map.prototype); t(() => Map.groupBy([1], () => -0).keys().next()); t(() => Map.groupBy('aab', x => x).get('a'));",
    "var o = {}; t(() => Map.groupBy([1, 2, 3], x => x % 2 ? o : 'even').get(o)); var closing = {[Symbol.iterator]() { return {next() { return {value: 1}; }, return() { print('closed'); return {}; }}; }}; t(() => Map.groupBy(closing, (x, k) => { if (k > 1) throw 'cb ' + k; })); t(() => Map.groupBy(new Set([3, 4, 5]), function (x, k) { 'use strict'; print(x, k, this, arguments.length); return k > 0; }).get(true)); t(() => { var l = [1, 2, 3]; return [...Map.groupBy(l, x => { if (x < 3 && l.length < 6) l.push(x * 10); return x > 9; }).values()]; });",
    // A map and a set where the library goes through an iterable.
    "t(() => Object.fromEntries(new Map([['a', 1], ['b', 2]]))); t(() => Object.fromEntries(new Map())); t(() => Object.fromEntries(new Set([['x', 1]]))); t(() => Object.groupBy(new Set([1, 1, 2]), x => x)); t(() => Object.groupBy(new Map([['a', 1]]), x => x[0])); t(() => new AggregateError(new Set([1, 2])).errors); t(() => Object.assign({}, new Map([['a', 1]]))); t(() => Object.entries(new Map([['a', 1]]))); t(() => JSON.stringify([new Map([[1, 2]]), new Set([1])]));",
    // Arrays from collections, and dates as keys.
    "t(() => Array.from(new Map([[1, 2], [3, 4]]))); t(() => Array.from(new Set([1, 2, 1]), x => x * 2)); t(() => Array.from(new Map([['a', 1]]).values())); t(() => [0].concat(new Set([1])).length); t(() => { var s = new Set([3, 1, 2]); return [...s].sort().map(x => s.has(x)); }); t(() => { var d = new Date(5), m = new Map([[d, 'd'], [5, 'n']]); return [m.get(d), m.get(new Date(5)), m.get(+d)]; }); t(() => Map.prototype.get.call(Object.setPrototypeOf(new Date(0), null))); t(() => new Map([[1, new Map([[2, 3]])]]).get(1).get(2)); t(() => { var m = Map.groupBy([1, 2, 3, 4], x => x % 2 === 0); return [m.get(true), m.get(false)].flat(); });",
];

#[test]
fn map_group_by_answers_as_chrome_does() {
    as_chrome("MAP_GROUP_BY", showing(MAP_GROUP_BY));
}

/// A map and a set with as many entries as they can have. Chrome's answers are for its limit, 2^24; here it is 64.
const COLLECTION_LIMIT: &[&str] = &[
    // Each finds the largest size by itself, so that it says the same in an engine whose limit is another.
    "var m = new Map(), k = 0, message, N; try { for (;;) m.set(k++, 0); } catch (e) { message = e.name + ': ' + e.message; } N = m.size; print(message, k - N, m.has(N), m.set(N - 1, 'kept') === m, m.get(N - 1), m.size === N); var add = x => { try { m.set(x, 1); return 'took'; } catch (e) { return e.message; } }, d = 0, i = m.keys(); i.next(); [1, 2, N / 4, N / 2 - 1, N / 2].forEach(stop => { for (; d < stop; d++) m.delete(d); print(stop === N / 2 ? 'half' : 'fewer', add('n'), m.has('n')); }); print(i.next().value === N / 2, m.size === N / 2 + 1);",
    "var m = new Map(), k = 0, N; try { for (;;) m.set(k++, 0); } catch (e) { N = m.size; } m.clear(); for (k = 0; k < N / 2; k++) m.set(k, 0); m.delete(0); m.delete(1); try { for (;;) m.set(k++, 0); } catch (e) { print(m.size === N, k - N); } m.clear(); for (k = 0; k < N / 2 + 1; k++) m.set(k, 0); m.delete(0); m.delete(1); try { for (;;) m.set(k++, 0); } catch (e) { print(m.size === N - 2, k - N); } m.clear(); m.set(1, 1); print(m.size);",
    "var s = new Set(), k = 0, N; try { for (;;) s.add(k++); } catch (e) { N = s.size; print(e.name + ': ' + e.message); } s = null; [N / 4 + 1, N / 4, N / 4 - 1].forEach(left => { var s = new Set(), k = 0, i = 0; for (; k < N / 2 + 1; k++) s.add(k); for (; s.size > left; i++) s.delete(i); try { for (;;) s.add(k++); } catch (e) { print(left - N / 4, s.size === N ? 'all places' : 'places lost'); } });",
];

#[test]
fn a_full_collection_answers_as_in_chrome() {
    as_chrome_in("COLLECTION_LIMIT", showing(COLLECTION_LIMIT), |stress| SgEngine::with_table_most(stress, 64));
}

/// A bigint is a key by its value, which no store compares yet: a program with one stops. Whoever builds that records
/// Chrome's answers for these.
const BIGINT_KEYS: &[&str] = &[
    "print(new Map([[1n, 1]]).get(1n));",
    "print(new Map([[1, 1]]).has(1n));",
    "print(new Map().delete(1n));",
    "var s = new Set(); s.add(2n); print(s.size);",
    "print(new Set([1]).union(new Set([1n])).size);",
    "print(Map.groupBy([1], () => 1n).size);",
];

#[test]
fn a_bigint_as_a_key_stops_the_program() {
    must_stop(BIGINT_KEYS);
}
