//! What `for`-`in`, `Object.keys`, `Object.values`, `Object.entries`, `Object.assign` and property descriptors make of
//! an object: one whose shape answers, and every sort that has to be asked key by key.
use super::*;

/// `L(o)`: what each way of listing gives. `T(f)`: what `f` gives or throws. `D(o, n)`: a property.
const HELP: &str = r"function J(v) { return JSON.stringify(v, function (k, v) { return v === undefined ? 'undefined' : typeof v === 'function' ? 'f ' + v.name : typeof v === 'symbol' ? String(v) : Object.is(v, -0) ? '-0' : v; }); }
function T(f) { try { return J(f()); } catch (e) { return e.name + ': ' + e.message; } }
function D(o, n) { var d = Object.getOwnPropertyDescriptor(o, n); return d ? J(d) : 'none'; }
function L(o) { var s = []; for (var k in o) s.push(k); print('in', J(s)); print('keys', T(function () { return Object.keys(o); })); print('values', T(function () { return Object.values(o); })); print('entries', T(function () { return Object.entries(o); })); print('assign', T(function () { var to = Object.assign({}, o); return [Reflect.ownKeys(to).map(String), to]; })); }
";

const LISTED: &[&str] = &[
    // Sorts of objects and of properties.
    r"L({}); L({a: 1, b: 'two', c: null, d: undefined, e: -0, f: NaN, g: {h: 1}}); L({a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7, h: 8, i: 9, j: 10, k: 11}); L(Object.create(null)); var n = Object.create(null); n.x = 1; n.__proto__ = 2; L(n); L({get a() { return 1; }, b: 2, set c(v) {}}); L({a: 1, [Symbol('s')]: 2, b: 3, [Symbol.iterator]: 4});",
    r"var o = {a: 1, b: 2, c: 3}; Object.defineProperty(o, 'b', {enumerable: false}); L(o); Object.defineProperty(o, 'b', {enumerable: true}); L(o); Object.defineProperty(o, 'a', {get: function () { return 'got'; }}); L(o); Object.defineProperty(o, Symbol('hidden'), {value: 1}); L(o); L(Object.freeze({a: 1, b: 2})); L(Object.seal({a: 1})); delete o.a; L(o); delete o.c; L(o); o.a = 5; L(o);",
    r"L([]); L([1, , 3]); var a = []; a.x = 1; a.y = 2; L(a); a = [1]; a.x = 2; a.length = 0; L(a); a = []; a.length = 3; L(a); L({1: 'a', x: 1, 0: 'b', '-1': 2, '01': 3}); a = {x: 1}; a[7] = 1; delete a[7]; L(a); var big = {}; for (var i = 0; i < 1100; i++) big['k' + i] = i; print(Object.keys(big).length, Object.values(big)[1099], Object.keys(Object.assign({}, big)).pop()); var n = 0; for (var k in big) n += big[k]; print(n);",
    r"function f(a, b) { return arguments; } L(f); f.x = 1; f.prototype.y = 2; L(f); L(f(1, 2)); L(new f()); L(function () { 'use strict'; return arguments; }(1)); L(class { static a = 1; static b() {} static #p = 2; }); L(new (class A { #p = 1; x = 2; get y() { return 3; } z = 4; })()); L('ab'); L(Object('ab')); var w = Object('ab'); w.x = 1; L(w); L(5); L(true); L(Symbol('q')); L(Object(1n)); L(T(function () { Object.keys(null); })); print(T(function () { return Object.values(); }), T(function () { return Object.assign(null, {}); }), T(function () { return Object.entries(undefined); }));",
    r"L(new Uint8Array([5, 6])); var t = new Uint8Array(2); t.x = 1; L(t); L(new Map([[1, 2]])); L(new Date(0)); L(/x/g); L(new Error('e')); var e = new Error('e'); e.code = 7; L(e); L(Promise.resolve(1)); L(JSON); L(Math); L(new ArrayBuffer(2)); L(JSON.parse('{\u0022b\u0022: 1, \u0022a\u0022: [2], \u0022__proto__\u0022: 3}')); L(Object.getOwnPropertyDescriptor({a: 1}, 'a')); L('ab'.match(/(?<n>a)/)); L('ab'.match(/(?<n>a)/).groups);",
    // What is inherited.
    r"var p = {x: 1}, o = Object.create(p); L(o); o.a = 1; L(o); o.x = 2; L(o); Object.defineProperty(o, 'x', {enumerable: false}); L(o); var q = Object.create(o, {h: {value: 1}, v: {value: 2, enumerable: true}}); L(q); Object.setPrototypeOf(p, [7, 8]); L(q); Object.setPrototypeOf(p, null); L(q); delete p.x; L(q);",
    r"function up(p) { var o = Object.create(p); o.own = 1; L(o); } up([1]); up([]); up(Object('s')); up(new Uint8Array(1)); up(function () {}); up(new Proxy({a: 1}, {})); up(new Proxy({a: 1}, {ownKeys: function () { print('ownKeys'); return ['b', 'a']; }, getOwnPropertyDescriptor: function (t, k) { print('desc', k); return Reflect.getOwnPropertyDescriptor(t, k); }, getPrototypeOf: function () { print('proto'); return null; }})); var deep = {last: 1}; for (var i = 0; i < 40; i++) deep = Object.create(deep); up(deep); deep = null; for (var i = 0; i < 40; i++) deep = Object.create(deep); up(deep);",
    r"Object.prototype.up = 1; L({a: 1}); L([]); L({up: 2}); var s = []; for (var k in {a: 1}) { s.push(k); delete Object.prototype.up; } print(s); L({a: 1}); Object.defineProperty(Object.prototype, 'quiet', {value: 1, configurable: true}); L({a: 1}); Array.prototype.more = 1; L([]); L({}); delete Array.prototype.more; Object.prototype[3] = 1; L({a: 1}); delete Object.prototype[3]; L({a: 1}); Object.defineProperty(Object.prototype, 'a', {value: 9, configurable: true}); L({b: 1}); L({a: 1});",
    // Changes while a loop runs.
    r"function run(make, change) { var o = make(), s = [], n = 0; for (var k in o) { s.push(k); if (n++ < 9) change(o, k, n); } print(J(s)); } function abc() { return {a: 1, b: 2, c: 3}; } run(abc, function (o) { delete o.c; }); run(abc, function (o) { delete o.b; }); run(abc, function (o) { delete o.c; o.c = 1; }); run(abc, function (o) { delete o.c; o.d = 1; }); run(abc, function (o, k) { delete o[k]; }); run(abc, function (o, k, n) { o['n' + n] = 1; }); run(abc, function (o) { Object.defineProperty(o, 'b', {enumerable: false}); }); run(abc, function (o) { Object.defineProperty(o, 'b', {get: function () { print('no'); }}); }); run(abc, Object.freeze); run(abc, function (o) { o[0] = 1; }); run(abc, function (o) { delete o.c; Object.setPrototypeOf(o, {c: 1, d: 1}); }); run(abc, function (o) { delete o.b; delete o.c; Object.setPrototypeOf(o, new Proxy({c: 1}, {})); }); run(abc, function (o) { delete o.b; Object.prototype.b = 1; }); delete Object.prototype.b; run(abc, function (o, k, n) { if (n === 1) { delete o.c; delete o.b; o.c = 1; o.b = 2; } });",
    r"var o = {a: 1, b: 2, c: 3}; function* g() { for (var k in o) yield k; } var i = g(), j = g(); print(i.next().value, j.next().value); delete o.b; print(i.next().value, j.next().value, i.next().done, j.next().done); var s = []; for (var k in o) { for (var l in o) { s.push(k + l); if (s.length === 1) { o.d = 1; delete o.c; } } } print(s); s = []; for (var k in o) { for (var l in o) { if (l === 'd') break; s.push(l); } if (s.length > 1) continue; s.push(k); } print(s); var big = {}; for (var n = 0; n < 50; n++) big['k' + n] = n; s = 0; for (var k in big) { if (k === 'k10') for (n = 20; n < 50; n++) delete big['k' + n]; s++; } print(s);",
    // What comes out is an ordinary array.
    r"var o = {a: 1, b: 2}; for (var make of [Object.keys, Object.values]) { var l = make(o); print(Array.isArray(l), Object.getPrototypeOf(l) === Array.prototype, D(l, 'length'), D(l, 0), D(l, 2), make(o) === l); l.push('x', 'y', 'z'); l[9] = 1; print(J(l), l.length); l = make(o); l.length = 1; l[1] = 'q'; l.unshift('u'); print(J(l), J(make(o))); l = make({}); print(D(l, 'length'), l.push(1), J(l), J(l.concat(make(o)).sort().reverse())); Object.freeze(l = make(o)); print(T(function () { 'use strict'; l.push(1); })); } var v = Object.values({a: 1.5, b: 2, c: 'x', d: {}}); v[0] = v; print(v[0] === v, v.length, v.indexOf('x')); var seen = []; for (var k in o) seen.push(k); print(seen[0] === 'a', k.length, k + k);",
    r"var log = []; Object.defineProperty(Array.prototype, '0', {set: function () { log.push('set'); }, get: function () { log.push('get'); return 'up'; }, configurable: true}); var k = Object.keys({a: 1}), v = Object.values({a: 1}); print(D(k, 0), D(v, 0), log.length); var s = ''; for (var n in {a: 1, b: 2}) s += n; print(s, log.length); delete Array.prototype[0]; Array.prototype.constructor = null; print(Object.keys({a: 1}).length); var ownKeys = Reflect.ownKeys; Reflect.ownKeys = Object.getOwnPropertyNames = null; print(Object.keys({a: 1, b: 2}).join(), Object.values({a: 1, b: 2}).join()); Reflect.ownKeys = ownKeys;",
];

const ASSIGNED: &[&str] = &[
    r"var t = {}; print(Object.assign(t, null, undefined, 5, 'xy', true, {a: 1}, {a: 2, b: 3}) === t, J(t)); print(T(function () { return Object.assign(3, {a: 1}); }), typeof Object.assign(3), T(function () { return Object.assign('abc', {1: 'x'}); }), T(function () { return Object.assign('abc', {length: 5}); }), T(function () { return Object.assign('abc', {q: 5}); })); var o = {a: 1, b: 2}; print(J(Object.assign(o, o))); print(J(Object.assign([1, 2, 3], {length: 1, x: 2})), J(Object.assign([1, 2, 3], [9], {1: 8}))); print(Reflect.ownKeys(Object.assign({z: 1}, {b: 1, z: 2, a: 3})).join());",
    // A setter changes what is being copied.
    r"function run(change) { var from = {a: 1, b: 2, c: 3}, log = [], to = {set a(v) { log.push('a' + v); change(from); }, set b(v) { log.push('b' + v); }, set c(v) { log.push('c' + v); }, set d(v) { log.push('d' + v); }}; print(T(function () { Object.assign(to, from); return log; })); } run(function (f) {}); run(function (f) { delete f.c; }); run(function (f) { delete f.b; }); run(function (f) { delete f.b; f.b = 9; }); run(function (f) { delete f.c; f.d = 4; }); run(function (f) { delete f.c; delete f.b; f.c = 'C'; f.b = 'B'; }); run(function (f) { f.b = 7; f.d = 8; }); run(function (f) { Object.defineProperty(f, 'b', {enumerable: false}); }); run(function (f) { Object.defineProperty(f, 'c', {get: function () { return 'got'; }}); }); run(function (f) { Object.setPrototypeOf(f, {b: 'up'}); delete f.b; }); run(function (f) { Object.freeze(f); }); run(function (f) { throw new RangeError('stop'); });",
    r"var log = [], from = {get a() { log.push('get a'); delete this.b; this.d = 1; return 1; }, b: 2, c: 3, [Symbol('s')]: 4}; print(J(Object.assign({}, from)), J(log), Object.getOwnPropertySymbols(Object.assign({}, from)).length); var p = new Proxy({a: 1, b: 2}, {ownKeys: function (t) { log.push('keys'); return Reflect.ownKeys(t); }, getOwnPropertyDescriptor: function (t, k) { log.push('desc ' + k); return Reflect.getOwnPropertyDescriptor(t, k); }, get: function (t, k) { log.push('get ' + k); return t[k]; }}); print(J(Object.assign({}, p)), J(log)); log = []; var q = new Proxy({}, {set: function (t, k, v, r) { log.push('set ' + k); return k !== 'c'; }, defineProperty: function () { log.push('define'); return true; }}); print(T(function () { return Object.assign(q, {a: 1, b: 2, c: 3, d: 4}); }), J(log));",
    r"var to = Object.freeze({a: 1}); print(T(function () { return Object.assign(to, {a: 2}); }), T(function () { return Object.assign(to, {b: 2}); }), T(function () { return Object.assign(to, {}); })); to = {x: 1}; Object.defineProperty(to, 'r', {value: 1}); print(T(function () { return Object.assign(to, {x: 2, r: 3, y: 4}); }), J(to)); to = {get g() { return 1; }}; print(T(function () { return Object.assign(to, {g: 2}); })); var a = Object.defineProperty([1, 2], 'length', {writable: false}); print(T(function () { return Object.assign(a, {length: 5}); }), T(function () { return Object.assign(a, {x: 1, 5: 1}); }), J(a), a.x); Object.defineProperty(Object.prototype, 'sealed', {value: 1, configurable: true}); print(T(function () { return Object.assign({}, {sealed: 2}); })); delete Object.prototype.sealed; Object.defineProperty(Object.prototype, 'caught', {set: function (v) { print('caught', v); }, configurable: true}); print(D(Object.assign({}, {caught: 5}), 'caught')); print(J(Object.assign({}, JSON.parse('{\u0022__proto__\u0022: {\u0022z\u0022: 1}, \u0022y\u0022: 2}'))), Object.assign({}, JSON.parse('{\u0022__proto__\u0022: {\u0022z\u0022: 1}}')).z);",
];

const DESCRIBED: &[&str] = &[
    r"function use(d) { print(T(function () { var o = Object.defineProperty({}, 'k', d); return [D(o, 'k')]; }), T(function () { var o = {k: 1}; return [Reflect.defineProperty(o, 'k', d), D(o, 'k')]; }), T(function () { return D(Object.create(null, {k: d}), 'k'); })); } function g() {} function s(v) {} for (var d of [{}, {value: 1}, {value: undefined}, {value: 1, writable: true, enumerable: true, configurable: true}, {writable: 'yes', enumerable: '', configurable: NaN, value: d}, {get: g}, {set: s}, {get: g, set: s, enumerable: 1}, {get: undefined, set: undefined}, {get: null}, {get: 5}, {set: 'x'}, {set: {}}, {get: 5, set: 6}, {get: g, value: 1}, {get: undefined, writable: false}, {set: s, writable: true}, {get: 5, value: 1}, {other: 1, value: 2, [Symbol('v')]: 3}, {a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, value: 7, enumerable: true}, null, undefined, 5, 'value', Symbol('d'), [], [1], function () {}]) use(d);",
    // Fields that are inherited, hidden, computed or behind a proxy.
    r"function use(d) { print(T(function () { return D(Object.defineProperty({}, 'k', d), 'k'); })); } var log = []; function F() { this.enumerable = true; } F.prototype.value = 'up'; use(new F()); use(Object.create({value: 1, configurable: true})); use(Object.create({get value() { return 'got'; }})); var n = Object.create(null); n.value = 1; use(n); use(Object.create(null)); var h = {}; Object.defineProperty(h, 'value', {value: 'hidden'}); use(h); var d = {x: 1, value: 2, enumerable: true}; delete d.x; use(d); use(new (class { value = 1; #p = 2; get writable() { return true; } })()); var a = [1]; a.value = 2; use(a); var f = function () {}; f.value = 3; f.enumerable = 1; use(f); use(Object.freeze({value: 4})); use({1: 1, value: 5}); use(new Proxy({value: 1, enumerable: true}, {has: function (t, k) { log.push('has ' + k); return k in t; }, get: function (t, k) { log.push('get ' + k); return t[k]; }})); print(log.join()); log = []; var get = {}; ['set', 'get', 'value', 'writable', 'configurable', 'enumerable'].forEach(function (k) { Object.defineProperty(get, k, {get: function () { log.push(k); return k === 'set' || k === 'get' ? undefined : 1; }}); }); use(get); print(log.join());",
    // `Object.prototype` gets and loses a field between uses.
    r"function use() { return T(function () { return [D(Object.defineProperty({}, 'k', {value: 1}), 'k'), D(Object.defineProperties({}, {k: {configurable: true}}), 'k')]; }); } print(use()); Object.prototype.enumerable = true; print(use()); delete Object.prototype.enumerable; print(use()); Object.prototype.other = 1; print(use()); delete Object.prototype.other; Object.defineProperty(Object.prototype, 'writable', {get: function () { print('asked'); return true; }, configurable: true}); print(use()); delete Object.prototype.writable; print(use()); var bad = Object.create(null); bad.value = function () { return 5; }; bad.configurable = true; Object.defineProperty(Object.prototype, 'get', bad); print(use(), T(function () { return Object.defineProperty({}, 'k', {}); })); delete Object.prototype.get; print(use()); var set = Object.create(null); set.value = 5; set.configurable = true; Object.defineProperty(Object.prototype, 'set', set); print(use(), T(function () { return Object.defineProperty({}, 'k', {}); })); delete Object.prototype.set; print(use());",
    r"print(J(Object.getOwnPropertyDescriptors(Object.defineProperties({}, {a: {value: 1}, b: {get: undefined, enumerable: true}, [Symbol('c')]: {value: 2, writable: true}})))); print(T(function () { return Object.defineProperties({}, {a: {value: 1}, b: 5}); }), T(function () { return Object.defineProperties({}, {a: {get: 1}}); })); var o = {}, v = {big: 1}; for (var i = 0; i < 200; i++) Object.defineProperty(o, 'k' + i, {value: {i: i, v: v}, enumerable: i % 2 === 0, configurable: true}); print(Object.keys(o).length, o.k199.i, o.k0.v === v, D(o, 'k7')); print(T(function () { var p = new Proxy({}, {defineProperty: function (t, k, d) { print(J(Object.getOwnPropertyNames(d)), J(d)); return Reflect.defineProperty(t, k, d); }, getOwnPropertyDescriptor: function (t, k) { return {value: 1, configurable: true, enumerable: true}; }}); Object.defineProperty(p, 'x', {configurable: true, value: 1}); p.y = 2; return D(p, 'x'); }));",
];

/// Random objects, changed at random while they are listed. Each way of listing is asked twice: for the object, and
/// for a proxy of it, which is asked key by key whatever the object is.
fn random_programs() -> Vec<String> {
    let body = r"function dice(n) { seed ^= seed << 13; seed ^= seed >>> 17; seed ^= seed << 5; return (seed >>> 0) % n; } var S1 = Symbol('s1'), K = ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', S1, 1, 0, 'length'], count = 0;
function change(o, n) { var k = K[dice(dice(4) ? 8 : 12)]; switch (dice(n)) { case 0: case 1: case 2: case 3: case 4: case 5: o[k] = ++count; break; case 6: case 7: delete o[k]; break; case 8: delete o[Reflect.ownKeys(o).pop()]; break; case 9: Object.defineProperty(o, k, {enumerable: false, configurable: true}); break; case 10: Object.defineProperty(o, k, {enumerable: true}); break; case 11: Object.defineProperty(o, k, {get: function () { return 'g' + String(k); }, configurable: true, enumerable: true}); break; case 12: Object.setPrototypeOf(o, [Object.prototype, null, {b: 1, z: 2}, Object.create({y: 3}), [1]][dice(5)]); break; case 13: Object.freeze(o); } }
function all(o) { var s = []; for (var k in o) s.push(k); return J([s, Object.keys(o), Object.values(o), Object.entries(o), Reflect.ownKeys(Object.assign({}, o)).map(String), Object.assign({}, o)]); }
for (var round = 0; round < 60; round++) { var o = [{}, {}, {a: 1, b: 2, c: 3}, [], Object.create(null)][dice(5)]; for (var i = dice(12); i >= 0; i--) T(function () { change(o, 13); });
  var got = all(o), asked = all(new Proxy(o, {})); print(got); if (got !== asked) print('DIFFERS', asked);
  var s = [], left = 20; for (var k in o) { s.push(k); if (left-- > 0 && !dice(2)) T(function () { change(o, 14); }); } print(J(s));
  var from = {}, to = {}, log = []; for (i = dice(8); i >= 0; i--) from[K[dice(8)]] = ++count; K.slice(0, 8).forEach(function (k) { Object.defineProperty(to, k, {set: function (v) { log.push(k + v); if (!dice(3)) T(function () { change(from, 12); }); }}); }); print(T(function () { Object.assign(to, from); return log; })); }";
    (1..=12).map(|n| format!("var seed = {};\n{body}", n * 104_729)).collect()
}

fn helped(list: &[impl AsRef<str>]) -> Vec<String> {
    list.iter().map(|program| format!("{HELP}{}", program.as_ref())).collect()
}

#[test]
fn objects_list_their_properties_as_in_chrome() {
    as_chrome("LISTED", helped(LISTED));
}

#[test]
fn assign_copies_as_chrome_does() {
    as_chrome("ASSIGNED", helped(ASSIGNED));
}

#[test]
fn a_descriptor_is_read_as_in_chrome() {
    as_chrome("DESCRIBED", helped(DESCRIBED));
}

#[test]
fn random_objects_list_their_properties_as_in_chrome() {
    as_chrome("LISTED_RANDOM", helped(&random_programs()));
}

/// What `for-in` asks a proxy further up the chain, as it was before objects were listed by their shape.
const LISTED_GAPS: &[Gap] = &[
    Gap {
        program: r"var o = Object.create(new Proxy({a: 1}, {ownKeys: function () { print('ownKeys'); return ['b', 'a']; }, getOwnPropertyDescriptor: function (t, k) { print('desc', k); return Reflect.getOwnPropertyDescriptor(t, k); }, getPrototypeOf: function () { print('proto'); return {z: 1}; }})), s = []; o.own = 1; for (var k in o) s.push(k); print(J(s));",
        engine: Ok("ownKeys\nproto\ndesc b\nproto\ndesc a\ndesc z\nproto\n[\"own\",\"a\",\"z\"]\n# ok\n"),
        why: "Chrome lists no names from above a proxy that is itself a prototype; the engine does, as the specification's own sketch has it",
    },
    Gap {
        program: r"var o = {a: 1, b: 2, c: 3}, s = []; for (var k in o) { s.push(k); if (k === 'a') { delete o.b; delete o.c; Object.setPrototypeOf(o, new Proxy({c: 1}, {has: function (t, k) { print('has', k); return k in t; }, getOwnPropertyDescriptor: function (t, k) { print('desc', k); return Reflect.getOwnPropertyDescriptor(t, k); }})); } } print(J(s));",
        engine: Ok("has b\nhas c\n[\"a\",\"c\"]\n# ok\n"),
        why: "a proxy that comes into the chain during the loop is asked with its `has`; Chrome asks for the property's descriptor",
    },
];

#[test]
fn a_proxy_further_up_the_chain_is_a_known_gap() {
    known_gaps("LISTED_GAPS", HELP, LISTED_GAPS);
}
