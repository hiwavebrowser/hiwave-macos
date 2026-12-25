//! `WeakMap`, `WeakSet`, `WeakRef` and `FinalizationRegistry`: their lists.
use super::*;

/// Names, attributes, what the constructors take and what the methods refuse.
const WEAK_SHAPE: &[&str] = &[
    "['WeakMap', 'WeakSet', 'WeakRef', 'FinalizationRegistry'].forEach((n) => { var C = globalThis[n], P = C.prototype; print(n, C.name, C.length, a(globalThis, n), w(C, 'prototype'), Reflect.ownKeys(C).map(String).join(), Reflect.ownKeys(P).map(String).join()); Reflect.ownKeys(P).forEach((k) => { var d = Object.getOwnPropertyDescriptor(P, k), f = d.value; print(String(k), w(P, k), typeof f, typeof f === 'function' ? f.name + '|' + f.length + '|' + ('prototype' in f) : f); }); print(Object.getPrototypeOf(P) === Object.prototype, Object.getPrototypeOf(C) === Function.prototype); });",
    "var o = {}; print([new WeakMap(), new WeakSet(), new WeakRef(o), new FinalizationRegistry(() => 0)].map((x) => Object.prototype.toString.call(x) + Reflect.ownKeys(x).length + JSON.stringify(x)).join()); ['WeakMap', 'WeakSet', 'WeakRef', 'FinalizationRegistry'].forEach((n) => { t(() => globalThis[n]()); t(() => new globalThis[n]()); t(() => new globalThis[n](null) + ''); t(() => new globalThis[n](5)); t(() => new globalThis[n]({})  + ''); t(() => new globalThis[n]('ab')); });",
    "var o = {}, f = () => 0; ['WeakMap', 'WeakSet', 'WeakRef', 'FinalizationRegistry'].forEach((n) => { var C = globalThis[n], P = C.prototype; Reflect.ownKeys(P).forEach((k) => { if (typeof P[k] !== 'function' || k === 'constructor') return; [undefined, 5, {}, [], new Map(), new Set(), P, 'text', Symbol('s'), new WeakMap(), new WeakSet()].forEach((v) => { print(n, k); t(() => P[k].call(v, o, f)); }); }); });",
    "class M extends WeakMap { constructor(x) { super(x); this.own = 1; } set(k, v) { print('set'); return super.set(k, v); } } var k = {}, m = new M([[k, 1], [k, 2]]); print(m.get(k), m instanceof WeakMap, m.own, m.has(k), Object.getPrototypeOf(m) === M.prototype); class A extends WeakSet { add(v) { print('add'); return super.add(v); } } var s = new A([k, k]); print(s.has(k), s.delete(k), s.has(k), s.delete(k)); class W extends WeakRef {} print(new W(k).deref() === k, new W(k) instanceof W); class F extends FinalizationRegistry {} print(new F(() => 0) instanceof F, new F(() => 0).register(k)); print(Object.getPrototypeOf(Reflect.construct(WeakMap, [], Array)) === Array.prototype, Object.getPrototypeOf(Reflect.construct(WeakRef, [k], Object)) === Object.prototype);",
];

/// Which values can be keys, and how an iterable fills the two collections.
const WEAK_KEYS: &[&str] = &[
    "var bad = [undefined, null, true, 5, NaN, 'text', Symbol.for('registered')], good = [{}, [], () => 0, Symbol('s'), Symbol.iterator, Symbol(), new WeakMap()], m = new WeakMap(), s = new WeakSet(); bad.forEach((v) => { t(() => m.set(v, 1)); t(() => s.add(v)); print(m.get(v), m.has(v), m.delete(v), s.has(v), s.delete(v)); }); good.forEach((v, i) => { print(m.set(v, i) === m, s.add(v) === s, m.get(v), m.has(v), s.has(v)); }); good.forEach((v, i) => print(m.get(v), m.delete(v), m.has(v), m.delete(v), m.get(v), s.delete(v), s.has(v)));",
    "var m = new WeakMap(), k = {}, z = {}; m.set(k, undefined); print(m.has(k), m.get(k), m.has(z), m.get(z)); m.set(k, k); print(m.get(k) === k); m.set(k); print(m.has(k), m.get(k)); m.set(k, 3); print(m.get(k), m.get(), m.has(), m.delete()); Object.freeze(k); m.set(k, 'frozen'); print(m.get(k)); t(() => m.set()); t(() => new WeakSet().add());",
    "var m = new WeakMap(), k = {}, z = Symbol('z'); if (m.getOrInsert) { print(m.getOrInsert(k, 1), m.getOrInsert(k, 2), m.get(k)); print(m.getOrInsertComputed(z, (x) => { print(x === z, x.toString()); return 5; }), m.getOrInsertComputed(z, () => 6)); t(() => m.getOrInsert(5, 1)); t(() => m.getOrInsertComputed(5, () => { print('called'); })); t(() => m.getOrInsertComputed({}, 5)); t(() => m.getOrInsertComputed(5, 5)); t(() => m.getOrInsertComputed(k)); var n = {}; t(() => m.getOrInsertComputed(n, () => { m.set(n, 'inner'); return 'outer'; })); print(m.get(n)); t(() => m.getOrInsertComputed({}, () => { throw 'out'; })); m.getOrInsertComputed(n = {}, function () { print(this === globalThis, arguments.length); }); print(m.has(n)); }",
    "var k = {}; t(() => new WeakMap([k])); t(() => new WeakMap([5])); t(() => new WeakMap([[5, 1]])); t(() => new WeakSet([5])); t(() => new WeakMap(5)); t(() => new WeakSet({})); t(() => new WeakMap([[k, 1], 'x'])); t(() => new WeakMap([{ 0: k, 1: 'v' }]).get(k)); t(() => new WeakSet('a')); t(() => new WeakSet('').has(k)); t(() => new WeakMap([[Symbol.for('r'), 1]]));",
    "function it(v) { var n = 0; return { [Symbol.iterator]() { print('open'); return { next() { print('next'); return n++ ? { done: true } : { value: v, done: false }; }, return() { print('return'); return {}; } }; } }; } t(() => new WeakMap(it(5))); t(() => new WeakMap(it([5, 5]))); t(() => new WeakSet(it(5))); t(() => new WeakSet(it({})) instanceof WeakSet); var A = WeakMap.prototype.set; WeakMap.prototype.set = 5; t(() => new WeakMap([])); t(() => new WeakMap()  instanceof WeakMap); WeakMap.prototype.set = function (k, v) { print('mine', q(k), q(v)); }; new WeakMap([[1, 2], [3, 4]]); Object.defineProperty(WeakSet.prototype, 'add', { get() { print('add read'); return function (v) { print('add', v); }; } }); new WeakSet([1, 2]); new WeakSet(null); new WeakSet(undefined); WeakSet.prototype.add; Object.defineProperty(WeakSet.prototype, 'add', { value: null }); t(() => new WeakSet([1]));",
];

/// `WeakRef` and `FinalizationRegistry`, as far as a program can see them without a collector running.
const WEAK_REF: &[&str] = &[
    "var o = { n: 1 }, r = new WeakRef(o); print(r.deref() === o, r.deref().n, new WeakRef(o) === r, r.deref.call(new WeakRef(r)) === r); [undefined, null, 5, 'text', Symbol.for('r'), true].forEach((v) => t(() => new WeakRef(v))); [Symbol('s'), Symbol.iterator, () => 0, [], r].forEach((v) => print(new WeakRef(v).deref() === v)); print(WeakRef.prototype.constructor === WeakRef);",
    "var o = {}, tok = {}, r = new FinalizationRegistry(() => print('never')); print(r.register(o, 'held'), r.register(o, 'held', tok), r.register(o, 5, o), r.unregister(tok), r.unregister(tok), r.unregister(o), r.unregister({})); t(() => r.register(o, o)); t(() => r.register(5, 1)); t(() => r.register()); t(() => r.register(Symbol.for('r'), 1)); t(() => r.register(o, 1, 5)); t(() => r.register(o, 1, undefined)); t(() => r.register(o, 1, null)); t(() => r.unregister()); t(() => r.unregister(5)); t(() => r.unregister(Symbol.for('r'))); t(() => r.unregister(Symbol('s'))); var s = Symbol('t'); print(r.register(s, 1, s), r.unregister(s)); t(() => r.register(s, s)); t(() => r.register(NaN, NaN)); [undefined, 5, {}, 'text', Symbol('x')].forEach((v) => t(() => new FinalizationRegistry(v)));",
    "var r = new FinalizationRegistry(() => 0), a1 = {}, tok = {}; for (var i = 0; i < 10; i++) r.register({}, i, i % 2 ? tok : a1); print(r.unregister(a1), r.unregister(a1), r.unregister(tok), r.unregister(tok)); r.register(a1, 1, tok); var z = new FinalizationRegistry(() => 0); print(z.unregister(tok), r.unregister(tok)); print(typeof r.cleanupSome);",
    "print(Object.getOwnPropertyDescriptor(WeakRef.prototype, 'constructor').writable, delete WeakRef.prototype.constructor, 'constructor' in WeakRef.prototype, WeakRef.prototype.constructor === Object); var kind = (f) => { try { print(f()); } catch (e) { print(e.name); } }; kind(() => new WeakMap.prototype.get()); kind(() => new WeakRef.prototype.deref()); globalThis.WeakMap = 5; print(WeakMap); delete globalThis.WeakSet; print(typeof WeakSet); kind(() => { WeakRef = 3; return WeakRef; });",
    "var NT = (function () {}).bind(); Object.defineProperty(NT, 'prototype', { get() { print('prototype read'); return null; } }); [[WeakMap, []], [WeakSet, []], [WeakRef, [{}]], [FinalizationRegistry, [() => 0]]].forEach((p) => { print(Object.getPrototypeOf(Reflect.construct(p[0], p[1], NT)) === p[0].prototype); }); t(() => Reflect.construct(WeakRef, [5], NT)); t(() => Reflect.construct(FinalizationRegistry, [5], NT)); t(() => Reflect.construct(WeakMap, [5], NT));",
    "[new WeakMap(), new WeakSet(), new WeakRef({}), new FinalizationRegistry(() => 0)].forEach((p) => { Object.setPrototypeOf(p, null); t(() => Map.prototype.get.call(p)); }); var m = new WeakMap(), k = {}; WeakMap.prototype.set.call(m, k, 1); Object.setPrototypeOf(m, null); print(WeakMap.prototype.get.call(m, k), Object.isExtensible(m)); Object.freeze(m); WeakMap.prototype.set.call(m, k, 2); print(WeakMap.prototype.get.call(m, k));",
];

/// Many entries, and the uses programs have for them.
const WEAK_MANY: &[&str] = &[
    "var m = new WeakMap(), s = new WeakSet(), ks = [], i, sum = 0; for (i = 0; i < 20000; i++) { var k = i % 3 ? {} : Symbol(); ks.push(k); m.set(k, i); if (i % 2) s.add(k); } for (i = 0; i < 20000; i++) { if (m.get(ks[i]) !== i) print('wrong', i); if (s.has(ks[i]) !== (i % 2 === 1)) print('wrong set', i); if (i % 5 === 0) m.delete(ks[i]); } for (i = 0; i < 20000; i++) sum += m.has(ks[i]) ? 1 : 0; print(sum);",
    "var tag = new WeakMap(); class C { constructor(v) { tag.set(this, { v }); } get v() { return tag.get(this).v; } set v(x) { tag.get(this).v = x; } } var a1 = new C(1), b = new C(2); a1.v += 5; print(a1.v, b.v); var seen = new WeakSet(); function deep(o) { if (typeof o !== 'object' || o === null) return 1; if (seen.has(o)) return 0; seen.add(o); return Object.keys(o).reduce((n, k) => n + deep(o[k]), 1); } var x = { a: { b: [1, 2, { c: 3 }] } }; x.a.x = x; x.y = x.a; print(deep(x));",
];

#[test]
fn the_weak_collections_look_as_in_chrome() {
    as_chrome("WEAK_SHAPE", showing(WEAK_SHAPE));
}

#[test]
fn what_can_be_held_weakly_is_what_chrome_takes() {
    as_chrome("WEAK_KEYS", showing(WEAK_KEYS));
}

#[test]
fn references_and_registries_answer_as_in_chrome() {
    as_chrome("WEAK_REF", showing(WEAK_REF));
}

#[test]
fn many_entries_are_found_again() {
    as_chrome_unmoved("WEAK_MANY", showing(WEAK_MANY));
}

#[test]
fn planted_faults() {
    let tests: [(&str, fn()); 4] = [
        ("shape", the_weak_collections_look_as_in_chrome),
        ("keys", what_can_be_held_weakly_is_what_chrome_takes),
        ("ref", references_and_registries_answer_as_in_chrome),
        ("many", many_entries_are_found_again),
    ];
    let mut missed = Vec::new();
    for n in 0..=7 {
        sg_vm::FAULT.store(n, std::sync::atomic::Ordering::Relaxed);
        let seen: Vec<&str> = tests.iter().filter(|(_, test)| std::panic::catch_unwind(test).is_err()).map(|(name, _)| *name).collect();
        eprintln!("FAULT {n}: {seen:?}");
        if seen.is_empty() != (n == 0) {
            missed.push(n);
        }
    }
    sg_vm::FAULT.store(0, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(missed, [0u32; 0]);
    panic!("all noticed: the lines above say by which test");
}
