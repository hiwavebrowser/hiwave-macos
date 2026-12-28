//! `for`-`in`.
use super::*;

/// `for (key in object)`: the keys and their order, what a change during the loop does, what the key is given to,
/// and leaving early. Where the language leaves the loop open, it goes as V8's does.
const FOR_IN: &[&str] = &[
    // The keys, in order: indices, then names as added; then each prototype's that nothing nearer has.
    "var o = {b: 1, a: 2, 1: 'x', 0: 'y'}; var s = []; for (var k in o) s.push(k + ':' + typeof k); print(s);",
    "var o = {}; o[10] = 1; o[2] = 1; o.b = 1; o[-1] = 1; o['01'] = 1; o[4294967295] = 1; o[4294967294] = 1; var s = []; for (var k in o) s.push(k); print(s);",
    "var p = {a: 1, b: 2}; var o = Object.create(p); o.b = 3; o.c = 4; var s = []; for (var k in o) s.push(k + '=' + o[k]); print(s);",
    "var p = {a: 1, z: 1}; var o = Object.create(p); Object.defineProperty(o, 'a', {value: 1, enumerable: false}); var s = []; for (var k in o) s.push(k); print(s);",
    "var p = [5, 6]; var o = Object.create(p); o[1] = 'x'; var q = Object.create(o); q.w = 1; var r = []; for (var k in q) r.push(k); print(r);",
    "var a = [1, , 3]; a.x = 1; var s = []; for (var i in a) s.push(i); print(s); Array.prototype.zz = 1; Object.prototype.yy = 1; for (var i in [7]) s.push(i); delete Array.prototype.zz; delete Object.prototype.yy; print(s);",
    "var s = []; for (var k in 'ab') s.push(k); for (var k in 5) s.push(k); for (k in true) s.push(k); var w = Object('cd'); w.x = 1; w[5] = 1; for (var k in w) s.push(k); print(s);",
    "for (var k in null) print('x'); for (var k in undefined) print('y'); print(k); for (var k in {}) print('z'); print(k);",
    "function f() { var s = []; for (var k in arguments) s.push(k); return s; } print(f(7, 8)); function g() {} g.p = 1; for (var k in g) print(k); for (var k in new Error('x')) print(k); for (var k in Object.prototype) print(k); print('end');",
    "var z1 = 1; function z2() {} z3 = 2; var s = []; for (var k in globalThis) if (k[0] === 'z') s.push(k); print(s);",
    "var o = {}; for (var i = 0; i < 300; i++) o['k' + i] = i; var n = 0; var c = 0; for (var k in o) { n += o[k]; c++; } print(n, c);",
    // What changes while the loop runs.
    "var o = {a: 1, b: 2, c: 3}; for (var k in o) { print(k); delete o.b; }",
    "var o = {a: 1}; var n = 0; for (var k in o) { o['x' + n++] = 1; print(k); } print(Object.keys(o));",
    "var o = {a: 1, b: 2}; for (var k in o) { print(k); if (k === 'a') { delete o.b; o.b = 3; } }",
    "var p = {x: 1}; var o = Object.create(p); o.a = 1; for (var k in o) { print(k); p.y = 2; delete p.x; }",
    "var o = {a: 1, b: 2, c: 3}; for (var k in o) { print(k); Object.defineProperty(o, 'b', {enumerable: false}); } var q = {a: 1}; Object.defineProperty(q, 'b', {value: 2, enumerable: false, configurable: true}); for (var k in q) { print(k); Object.defineProperty(q, 'b', {enumerable: true}); }",
    "var a = {x: 1}; var b = {y: 2}; var o = Object.create(a); o.q = 1; for (var k in o) { print(k); Object.setPrototypeOf(o, b); }",
    "var p = {a: 1}; var o = Object.create(p); o.b = 1; for (var k in o) { print(k); o.a = 2; } var p2 = {a: 1}; var o2 = Object.create(p2); o2.b = 1; for (var k in o2) { print(k); Object.defineProperty(o2, 'a', {value: 1, enumerable: false}); }",
    "var a = [1, 2, 3]; var s = []; for (var i in a) { s.push(i); a.length = 1; } print(s); var b = [1]; for (var i in b) { s.push(i); b.push(9); if (s.length > 9) break; } print(s);",
    "for (var k in {a: 1, b: 2}) { print(k); k = 'z'; } print(k);",
    // What the key is given to.
    "var fs = []; for (var k in {a: 1, b: 2}) fs.push(function () { return k; }); print(fs[0](), fs[1]());",
    "var fs = []; for (let k in {a: 1, b: 2}) fs.push(function () { return k; }); print(fs[0](), fs[1]()); for (const k in {c: 1}) { print(k); } try { for (const k in {a: 1}) { k = 1; } } catch (e) { print(e.name); }",
    "var fs = []; for (let k in {a: 1, b: 2, c: 3}) { if (k === 'b') continue; fs.push(() => k); k += '!'; } print(fs.map(function (f) { return f(); }));",
    "try { for (let k in k) {} } catch (e) { print(e.name); } try { for (let k in {a: 1}) { (function () { return k; })(); let z = k; print(z); } } catch (e) { print(e.name); } var k = 'outer'; for (let k in {i: 1}) {} print(k);",
    "try { for (let q in (function () { return q; })()) {} } catch (e) { print(e.name); } try { for (const q in [q]) {} } catch (e) { print(e.name); }",
    "var t = {}; for (t.x in {a: 1, b: 2}) {} print(t.x); var arr = []; var i = 0; for (arr[i++] in {p: 1, q: 2}) {} print(arr, i);",
    "var log = []; function t() { log.push('target'); return {a: 1}; } var o = {}; for (o[(log.push('lhs'), 'k')] in t()) log.push('body'); print(log, o.k);",
    "var o = {set x(v) { print('set', v); }}; for (o.x in {a: 1, b: 2}) {} var n = null; try { for (n.x in {a: 1}) {} } catch (e) { print(e.name); } for (n.x in {}) {} print('untouched');",
    "for (g1 in {a: 1}) {} print(g1); const c = 1; try { for (c in {a: 1}) {} } catch (e) { print(e.name); }",
    "for (var k = 5 in {}) {} print(k); for (var j = (print('init'), 1) in {a: 1}) {} print(j);",
    "function f(o) { for (var k in o) { var inner = k; } return [k, inner]; } print(f({a: 1, b: 2}), f({}));",
    // Leaving early.
    "var s = ''; outer: for (var a in {x: 1, y: 2, z: 3}) { for (var b in {p: 1, q: 2}) { if (b === 'q') continue outer; if (a === 'z') break outer; s += a + b; } } print(s);",
    "function f(o) { for (var k in o) { try { return k; } finally { print('fin'); } } return 'none'; } print(f({a: 1}), f({}));",
    "var k; try { for (k in {a: 1, b: 2}) { throw k; } } catch (e) { print(e, k); } var n = 0; for (var k in {a: 1, b: 2, c: 3}) { try { if (k === 'b') continue; n++; } finally { n += 10; } } print(n);",
    "function f() { for (var k in {a: 1, b: 2}) { for (var j in {c: 1}) { if (k === 'b') return k + j; } } } print(f()); var s = []; for (var k in {a: 1, b: 2}) { switch (k) { case 'a': continue; default: s.push(k); } } print(s);",
    "var s = []; for (var k in {a: 1}) for (var j in {b: 1}) for (var i in 'xy') s.push(k + j + i); print(s); var d = 0; for (var k in {a: 1}) do { d++; if (d > 2) break; } while (true); print(d);",
    "'use strict'; var s = []; for (let k in {a: 1, b: 2}) { let v = k + '!'; s.push(() => v); } print(s[0](), s[1]()); for (var k in [1, 2]) s.push(k); print(s.length);",
    "var o = {a: 1, b: 2}; var g = {get a() { delete o.b; return 1; }}; for (var k in o) { g.a; print(k); }",
    "var p = {}; Object.defineProperty(p, 'h', {get: function () { return 1; }, enumerable: true}); var o = Object.create(p); for (var k in o) print(k, o[k]); var f = Object.freeze({a: 1}); for (var k in f) print(k);",
    // More of the same, found while building it.
    "var o = {a: {b: {c: 1}}}; function walk(x, d) { for (var k in x) { print(d + k); if (typeof x[k] === 'object') walk(x[k], d + ' '); } } walk(o, '');",
    "var r = []; for (var k in Object.create({p: 1}, {q: {value: 1, enumerable: true}, h: {value: 1}})) r.push(k); print(r);",
    "var o = Object.create(null); o.x = 1; o.y = 2; var r = []; for (var k in o) r.push(k); print(r);",
    "var a = []; a[5] = 1; a[1] = 1; a.length = 10; var r = []; for (var i in a) r.push(i); print(r);",
    "function f(a, b) { var r = []; for (var k in arguments) { r.push(k + '=' + arguments[k]); a = 'z'; } return r; } print(f(1, 2));",
    "var o = {a: 1, b: 2, c: 3}; var seen = []; for (var k in o) { seen.push(k); if (k === 'a') { delete o.c; o.c = 9; delete o.b; } } print(seen);",
    "var p = {b: 1}; var o = Object.create(p); o.a = 1; o.b = 2; for (var k in o) { print(k); delete o.b; }",
    "(function () { var o = {a: 1, b: 2}; var r = []; for (let k in o) { r.push(function () { return k; }); if (k === 'a') continue; break; } print(r.length, r[0](), r[1]()); })();",
    // The object, or one it inherits from, changes while the loop runs. The language leaves most of this open;
    // V8 lists the keys before the first turn and gives each one that is still there, anywhere, at its turn.
    "var p = {x: 1}; var o = Object.create(p); o.a = 1; for (var k in o) { print(k); p.y = 2; delete p.x; }",
    "var o = {a: 1, b: 2, c: 3}; for (var k in o) { print(k); Object.defineProperty(o, 'b', {enumerable: false}); }",
    "var q = {a: 1}; Object.defineProperty(q, 'b', {value: 2, enumerable: false, configurable: true}); for (var k in q) { print(k); Object.defineProperty(q, 'b', {enumerable: true}); }",
    "var o = {a: 1, b: 2, c: 3}; for (var k in o) { print(k); delete o.b; o.b = 9; o.d = 4; }",
    "var o = {a: 1, b: 2, c: 3}; for (var k in o) { print(k); delete o.c; } for (var k in o) print(k);",
    "var p = {b: 1, z: 2}; var o = Object.create(p); o.a = 1; o.b = 2; for (var k in o) { print(k); delete o.b; }",
    "var p = {b: 1, z: 2}; var o = Object.create(p); o.a = 1; Object.defineProperty(o, 'z', {value: 1, enumerable: false, configurable: true}); for (var k in o) { print(k); delete o.z; }",
    "var p = {m: 1}; var q = {n: 2}; var o = Object.create(p); o.a = 1; for (var k in o) { print(k); Object.setPrototypeOf(o, q); }",
    "var p = {m: 1}; var q = {m: 2, n: 3}; var o = Object.create(p); o.a = 1; for (var k in o) { print(k); Object.setPrototypeOf(o, q); }",
    "var a = [1, 2, 3]; for (var k in a) { print(k); a.length = 1; } var b = [1, 2, 3]; for (var k in b) { print(k); b.push(9); if (b.length > 8) break; }",
    "var a = [1, 2, 3]; a.x = 1; for (var k in a) { print(k, typeof k); delete a[1]; a[5] = 1; }",
    "var o = {b: 1, 2: 1, a: 1, 1: 1}; var p = {c: 1, 0: 1, b: 2}; Object.setPrototypeOf(o, p); for (var k in o) print(k);",
    "var o = {a: 1}; var n = 0; for (var k in o) { o['k' + n] = 1; n++; if (n > 5) break; } print(n, Object.keys(o).length);",
    "var o = {a: 1, b: 2}; for (var k in o) { print(k); o = {z: 1}; } print(Object.keys(o));",
    "var p = {x: 1}; var o = Object.create(p); o.a = 1; o.b = 2; for (var k in o) { print(k); delete o.b; p.b = 3; }",
    "var o = {a: 1, b: 2, c: 3}; for (var k in o) { print(k); if (k === 'a') { delete o.b; Object.prototype.b = 1; } } delete Object.prototype.b;",
    "var o = {a: 1}; Object.prototype.zz = 1; for (var k in o) print(k); for (var k in []) print(k); for (var k in function () {}) print(k); delete Object.prototype.zz; for (var k in o) print(k);",
    "function f(a, b) { for (var k in arguments) { print(k); delete arguments[1]; } } f(1, 2, 3); var e = new Error('x'); e.q = 1; for (var k in e) print(k);",
    "var o = {a: 1, b: 2, c: 3}; var seen = []; for (var k in o) { seen.push(k); for (var j in o) { seen.push(j); if (j === 'b') delete o.c; } } print(seen);",
    "var o = {}; Object.defineProperty(o, 'g', {get: function () { print('get'); return 1; }, enumerable: true, configurable: true}); o.h = 2; for (var k in o) { print(k); } var c = Object.create(o); c.h = 3; for (var k in c) print(k);",
    "var o = {a: 1, b: 2}; Object.freeze(o); for (var k in o) print(k); var p = Object.create(o, {c: {value: 1, enumerable: true}, d: {value: 2, enumerable: false}}); for (var k in p) print(k); print(Object.keys(p));",
    "var o = {a: 1, b: 2, c: 3}; for (var k in o) { print(k); Object.defineProperty(o, 'c', {get: function () { return 1; }, enumerable: false, configurable: true}); }",
    "var o = {5: 1, a: 1, 3: 1}; for (var k in o) { print(k); o[4] = 1; o[7] = 1; delete o[5]; }",
];

#[test]
fn for_in_answers_as_chrome_does() {
    as_chrome("FOR_IN", FOR_IN.iter().map(|p| (*p).to_owned()).collect());
}

/// The fork makes a global here. Chrome for Testing 148.0.7778.216 throws, as strict code must for a name that does
/// not exist.
#[test]
fn for_in_into_a_name_that_does_not_exist_throws_in_strict_code() {
    let got = on_script_thread(|| {
        let source = "(function () { 'use strict'; try { for (g2 in {a: 1}) {} } catch (e) { print(e.name); } })(); print(typeof g2);";
        SgEngine::new().try_run(source).map(|o| o.render())
    });
    assert_eq!(got.as_deref(), Ok("ReferenceError\nundefined\n# ok\n"));
}
