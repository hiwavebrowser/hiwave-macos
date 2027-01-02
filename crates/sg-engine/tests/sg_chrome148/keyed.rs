//! `o[k]` with a string in `k`, at one place of the code that meets many keys and many shapes: more than the place
//! itself remembers. Each program first reads and writes through `rd` and `wr` until they have seen every key on
//! several shapes, then changes something an earlier access could have been remembered by, and looks again.
use super::*;

const MANY: &str = r#"var log = [];
function rd(o, k) { return o[k]; }
function wr(o, k, v) { o[k] = v; }
function swr(o, k, v) { 'use strict'; o[k] = v; }
var keys = ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j'];
function fresh(n) { var o = {}; for (var i = 0; i < n; i++) wr(o, keys[i], i); return o; }
function warm() { for (var r = 0; r < 4; r++) for (var n = 1; n <= keys.length; n++) { var o = fresh(n); for (var i = 0; i < keys.length; i++) { rd(o, keys[i]); if (i < n) { wr(o, keys[i], i); swr(o, keys[i], i); } } } }
function all(o) { var s = []; for (var i = 0; i < keys.length; i++) s.push(String(rd(o, keys[i]))); return s.join(','); }
function told(f) { try { var r = f(); return r === undefined ? 'undefined' : String(r); } catch (e) { return e.name; } }
function show() { var l = log.join(', '); log = []; print([].join.call(arguments, ' | ') + (l ? ' | ' + l : '')); }
warm();
"#;

const KEYED: &[&str] = &[
    // Nothing in the way: what was written is read, in the order it was added.
    "var o = fresh(10), p = fresh(3); wr(p, 'h', 'late'); show(all(o), all(p), Object.keys(p).join(''), JSON.stringify(fresh(4)));",
    // A property becomes an accessor between two accesses.
    "var o = fresh(6); show(rd(o, 'c')); Object.defineProperty(o, 'c', {get: function () { log.push('get'); return 'got'; }, set: function (v) { log.push('set ' + v); }, configurable: true}); \
     show(rd(o, 'c')); wr(o, 'c', 1); swr(o, 'c', 2); show(all(o)); Object.defineProperty(o, 'c', {value: 'plain', writable: true}); show(rd(o, 'c')); wr(o, 'c', 3); show(rd(o, 'c'));",
    // A getter alone, and a property that may not be written: quietly, and with a TypeError in strict code.
    "var o = fresh(6); Object.defineProperty(o, 'b', {get: function () { return 'only'; }, configurable: true}); wr(o, 'b', 1); show(rd(o, 'b'), told(function () { swr(o, 'b', 2); }), rd(o, 'b')); \
     var p = fresh(6); Object.defineProperty(p, 'd', {writable: false}); wr(p, 'd', 'no'); show(rd(p, 'd'), told(function () { swr(p, 'd', 'no'); }), rd(p, 'd'), all(p));",
    // A key is deleted and comes back, at the end.
    "var o = fresh(8); delete o.c; show(String(rd(o, 'c')), all(o), Object.keys(o).join('')); wr(o, 'c', 'again'); show(rd(o, 'c'), Object.keys(o).join('')); \
     var p = fresh(8); delete p.h; show(String(rd(p, 'h')), Object.keys(p).join('')); swr(p, 'h', 'back'); show(rd(p, 'h'), Object.keys(p).join(''));",
    // The prototype gains a key that was read as missing, then a setter and a fixed value for keys that were added.
    "var o = fresh(3); show(String(rd(o, 'j')), String(rd(o, 'i'))); Object.prototype.j = 'from proto'; show(rd(o, 'j'), rd(fresh(2), 'j')); wr(o, 'j', 'own'); show(rd(o, 'j'), rd(fresh(3), 'j')); delete Object.prototype.j; \
     show(String(rd(fresh(3), 'j'))); Object.defineProperty(Object.prototype, 'e', {set: function (v) { log.push('set e=' + v); }, configurable: true}); var p = fresh(4); wr(p, 'e', 1); swr(p, 'e', 2); \
     show(Object.keys(p).join(''), String(rd(p, 'e'))); delete Object.prototype.e; Object.defineProperty(Object.prototype, 'f', {value: 'fixed', writable: false, configurable: true}); var q = fresh(5); wr(q, 'f', 1); \
     show(Object.keys(q).join(''), rd(q, 'f'), told(function () { swr(q, 'f', 2); })); delete Object.prototype.f; var s = fresh(5); wr(s, 'f', 'mine'); show(Object.keys(s).join(''), rd(s, 'f'));",
    // An object's own prototype is changed, to one with a setter, and to none.
    "var parent = {}; Object.defineProperty(parent, 'g', {set: function (v) { log.push('parent g=' + v); }, get: function () { return 'parent g'; }}); parent.i = 'parent i'; \
     var o = fresh(6); show(String(rd(o, 'g')), String(rd(o, 'i'))); Object.setPrototypeOf(o, parent); wr(o, 'g', 1); show(rd(o, 'g'), rd(o, 'i'), Object.keys(o).join('')); wr(o, 'i', 'own i'); show(rd(o, 'i'), parent.i); \
     var n = fresh(2); Object.setPrototypeOf(n, null); wr(n, 'h', 8); show(rd(n, 'h'), String(rd(n, 'toString')), String(rd(fresh(2), 'toString') === Object.prototype.toString));",
    // No more properties, none changed, none removed.
    "var o = fresh(4); Object.preventExtensions(o); wr(o, 'e', 1); wr(o, 'a', 'changed'); show(all(o), told(function () { swr(o, 'e', 1); }), Object.keys(o).join('')); \
     var p = fresh(4); Object.seal(p); wr(p, 'e', 1); wr(p, 'b', 'changed'); show(all(p), told(function () { swr(p, 'f', 1); })); \
     var q = fresh(4); Object.freeze(q); wr(q, 'e', 1); wr(q, 'b', 'changed'); show(all(q), told(function () { swr(q, 'b', 1); }), told(function () { swr(q, 'e', 1); })); show(all(fresh(4)), Object.keys(fresh(5)).join(''));",
    // A proxy has its say at every access, and so has what it stands for.
    "var t = fresh(5), p = new Proxy(t, {get: function (o, k, r) { log.push('get ' + String(k)); return Reflect.get(o, k, r); }, set: function (o, k, v, r) { log.push('set ' + String(k)); return Reflect.set(o, k, v, r); }}); \
     show(rd(p, 'b'), String(rd(p, 'i'))); wr(p, 'b', 'via'); swr(p, 'i', 'new'); show(rd(t, 'b'), rd(t, 'i'), Object.keys(t).join('')); var plain = new Proxy(fresh(3), {}); wr(plain, 'j', 1); show(rd(plain, 'j'), rd(plain, 'a')); \
     var child = Object.create(p); show(rd(child, 'c')); wr(child, 'c', 'own'); show(rd(child, 'c'), rd(t, 'c'), Object.keys(child).join(''));",
    // Keys that are indices, or look nearly like one.
    "var o = fresh(4), ks = ['0', '1', '-0', '01', '1.5', '4294967294', '4294967295', '1e3', ' 1', '']; for (var i = 0; i < ks.length; i++) wr(o, ks[i], 'v' + i); \
     show(Object.keys(o).join('|'), ks.map(function (k) { return rd(o, k); }).join(','), rd(o, 0), rd(o, 1), String(rd(o, 1.5))); \
     var a = [1, 2, 3]; for (var r = 0; r < 3; r++) for (var i = 0; i < ks.length; i++) wr(a, ks[i], 'w' + i); show(a.length, Object.keys(a).join('|'), rd(a, '0'), rd(a, '1'), String(rd(a, '2')), rd(a, 'length')); \
     wr(a, 'length', 1); show(a.length, rd(a, 'length'), String(rd(a, '1')), told(function () { wr(a, 'length', -1); }));",
    // Symbols, and strings that are the text of one.
    "var syms = []; for (var i = 0; i < 8; i++) syms.push(Symbol('s' + i)); var o = fresh(3); for (var r = 0; r < 3; r++) for (var i = 0; i < 8; i++) { wr(o, syms[i], i + r); rd(o, syms[i]); } \
     wr(o, 'Symbol(s1)', 'text'); wr(o, Symbol.iterator, 'it'); show(syms.map(function (s) { return rd(o, s); }).join(','), rd(o, 'Symbol(s1)'), rd(o, Symbol.iterator), Object.getOwnPropertySymbols(o).length, Object.keys(o).join('|'));",
    // An object with so many keys, or so many removed, that it is kept another way.
    "var big = {}; for (var i = 0; i < 3000; i++) wr(big, 'k' + i, i); var sum = 0; for (var i = 0; i < 3000; i++) sum += rd(big, 'k' + i); show(sum, Object.keys(big).length, String(rd(big, 'k3000'))); \
     for (var i = 0; i < 3000; i += 2) delete big['k' + i]; for (var r = 0; r < 3; r++) for (var i = 0; i < 40; i++) wr(big, 'k' + i, 'r' + r); show(rd(big, 'k0'), rd(big, 'k1'), rd(big, 'k2999'), Object.keys(big).length, Object.keys(big).slice(-3).join('|')); \
     Object.defineProperty(big, 'k1', {get: function () { return 'getter'; }}); wr(big, 'k1', 1); show(rd(big, 'k1'), told(function () { swr(big, 'k1', 1); })); \
     var o = fresh(10); for (var i = 0; i < 9; i++) delete o[keys[i]]; wr(o, 'a', 'a2'); show(all(o), Object.keys(o).join(''));",
    // What is not a plain object: functions, arrays, strings and their objects, typed arrays, arguments, null and undefined.
    "function f(x, y) {} show(rd(f, 'length'), rd(f, 'name'), typeof rd(f, 'prototype'), typeof rd(f, 'call')); wr(f, 'name', 'n'); wr(f, 'a', 1); show(rd(f, 'name'), rd(f, 'a'), told(function () { swr(f, 'name', 'n'); })); \
     var s = new String('abc'); wr(s, 'a', 1); wr(s, 'length', 9); show(rd(s, 'length'), rd(s, 'a'), rd('xyz', 'length'), String(rd('xyz', 'a')), told(function () { swr('xyz', 'a', 1); }), told(function () { wr('xyz', 'a', 1); })); \
     var t = new Uint8Array(4); wr(t, 'a', 7); wr(t, 'length', 9); show(rd(t, 'length'), rd(t, 'a'), rd(t, 'byteLength'), String(rd(t, '9')), String(rd(t, '-0'))); \
     var args = (function () { return arguments; })(1, 2); wr(args, 'a', 5); wr(args, 'length', 7); show(rd(args, 'length'), rd(args, 'a'), typeof rd(args, 'callee')); \
     show(told(function () { rd(null, 'a'); }), told(function () { wr(undefined, 'a', 1); }), String(rd(5, 'a')), typeof rd(5, 'toFixed'), String(rd(true, 'b')));",
    // A getter and a setter of the prototype run each time, with the object they were reached from.
    "var proto = {get c() { log.push('get on ' + (this === proto ? 'proto' : 'child')); return this.a; }, set d(v) { log.push('set on ' + (this === proto ? 'proto' : 'child')); }}; \
     for (var r = 0; r < 3; r++) { var o = Object.create(proto); for (var i = 0; i < 2 + r; i++) wr(o, keys[i], i + r); show(rd(o, 'c')); wr(o, 'd', 1); show(Object.keys(o).join('')); } \
     Object.defineProperty(proto, 'c', {value: 'now a value', writable: true}); var o = Object.create(proto); wr(o, 'a', 0); show(rd(o, 'c')); wr(o, 'c', 'own'); show(rd(o, 'c'), proto.c, Object.keys(o).join(''));",
    // The same names on a class's objects, on its statics and on one made with no prototype, by turns.
    "class A { constructor(n) { for (var i = 0; i < n; i++) wr(this, keys[i], 'A' + i); } get i() { return 'A.i'; } static j = 'static j'; } var dict = Object.create(null); \
     for (var r = 0; r < 4; r++) for (var n = 1; n < 8; n++) { var o = new A(n); wr(dict, keys[n], rd(o, keys[n - 1])); rd(A, 'j'); rd(o, 'i'); } \
     show(all(new A(9)), all(dict), rd(A, 'j'), String(rd(A, 'a')), rd(new A(1), 'i')); wr(new A(2), 'i', 1); show(told(function () { swr(new A(2), 'i', 1); }), rd(new A(2), 'i'));",
];

fn programs() -> Vec<String> {
    KEYED.iter().map(|p| format!("{MANY}{p}")).collect()
}

/// Run by `cargo test -p sg-engine --test sg_chrome148`; on the browser's store also with a collection at every
/// allocation, and compiled at the first call where there is machine code (`KEYED` is one of `SHORT_WAYS`).
#[test]
fn keyed_access_at_a_place_of_many_keys_answers_as_chrome_does() {
    as_chrome("KEYED", programs());
}
