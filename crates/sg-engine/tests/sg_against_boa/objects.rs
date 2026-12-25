//! Objects, properties and their descriptors.
use super::*;

/// Objects, arrays, properties, `this` and `new`, with no library but `print`: nothing here may depend on a built-in.
const OBJECTS: &[&str] = &[
    // Literals and keys.
    "var o = {a: 1, 'b c': 2, 3: 'three', [1 + 1]: 'two'}; print(o.a, o['b c'], o[3], o['3'], o[2], o.missing, typeof o, typeof o.a);",
    "var o = {}; o.x = 1; o['y'] = 2; o.x += 5; o.y++; ++o.y; o.z ??= 9; o.z ||= 1; o.x &&= o.x + 1; print(o.x, o.y, o.z, o.x--, o.x, --o.x, o.w++, o.w);",
    "var o = {}; o[1] = 'a'; o['1'] += 'b'; o[1.0] += 'c'; o['01'] = 'd'; o[-0] = 'z'; o[1e21] = 'big'; o[0.5] = 'half'; \
     print(o[1], o['01'], o[0], o['0'], o['1e+21'], o['0.5'], o[true], o[null] = 'n', o['null'], o[undefined], o['-0'], o[4294967295] = 1, o['4294967295']);",
    "var k = {toString() { return 'kk'; }}, o = {}; o[k] = 1; o[k] += 1; o[k]++; print(o.kk, k in o, 'kk' in o, delete o[k], o.kk);",
    "var k = 'dyn'; var o = {[k + '1']() { return 1; }, get [k]() { return 2; }, [k + 2]: 3, v: k}; print(o.dyn1(), o.dyn, o.dyn2, o.v);",
    "var o = {a: 1, a: 2, get b() { return 1; }, b: 3, c: 4, get c() { return 5; }}; print(o.a, o.b, o.c); o.c = 9; print(o.c);",
    "var a = 1, b = 'two'; var o = {a, b, c() { return this.a + this.b; }}; print(o.a, o.b, o.c(), typeof o.c, o.c.name, o.c.length, o.c.prototype);",
    "var n = 0; function id(x) { n = n * 10 + x; return 'k' + x; } var o = {[id(1)]: id(2), [id(3)]: id(4)}; print(n, o.k1, o.k3);",
    // Arrays.
    "var a = [1, 2, , 4]; print(a.length, a[0], a[2], a[3], a[4], 2 in a, 3 in a, 'length' in a, '3' in a, 4 in a); a[6] = 7; print(a.length, a[5]); a.length = 2; print(a.length, a[3], a[1]);",
    "var a = []; for (var i = 0; i < 100; i++) a[a.length] = i * 2; var t = 0; for (var i = 0; i < a.length; i++) t += a[i]; print(t, a.length, a[99], a['99'], a[1.5], a[-1], a['099']);",
    "var m = [[1, 2], [3, 4]]; m[1][0] += 10; m[0][m[0].length] = m[1]; print(m[1][0], m[0].length, m.length, m[0][2][1], m[0][2] === m[1], typeof m);",
    "var a = [1, 2, 3]; a.length = 0; print(a.length, a[0]); a[2] = 1; print(a.length, 0 in a, a[0]); a['5'] = 2; print(a.length); a.x = 9; print(a.length, a.x); a.length = '2'; print(a.length, a[2]);",
    "var a = [1]; try { a.length = -1; } catch (e) { print(e.name); } try { a.length = 1.5; } catch (e) { print(e.name); } a.length = {valueOf() { return 3; }}; print(a.length, a[0]); a.length = 4294967296;",
    "var b = []; b[4294967294] = 1; b[4294967295] = 2; print(b.length, b[4294967295], b[4294967294], b[0]); b.length = 1; print(b.length, b[4294967294], b[4294967295]);",
    "var a = [, 1, , 2]; print(a.length, 0 in a, 1 in a, a[0]); a[10] = 3; print(a.length, 5 in a, 10 in a); a.length = 100000; print(a.length, a[99999], a[10]); a[1] = 9; a[0] = 8; print(a[0], a[1], delete a[0], a[0], a.length);",
    "var a = [1, 2, 3]; print(delete a[1], a.length, a[1], 1 in a, delete a.length, a.length, delete a[7], delete a.nope); a[1] = 5; print(a[1], a.length);",
    "function fill(n) { var a = []; for (var i = 0; i < n; i++) a[i] = [i, [i + 1]]; return a; } var a = fill(300), t = 0; for (var i = 0; i < a.length; i++) t += a[i][0] + a[i][1][0]; print(t);",
    // Strings and other primitives as objects.
    "var s = 'h\\u00e9llo'; print(s.length, s[0], s[1], s[5], s['2'], 'abc'['length'], ''.length, typeof s[0], s[-1], s['01'], 0 in [s], ('a' + 'b').length);",
    "print((5).x, true.y, (1.5)['z'], 'a'.b, (0)[0]); var n = 5; n.x = 1; print(n.x); var s = 'abc'; s.length = 9; s[0] = 'z'; s.w = 1; print(s, s.length, s.w);",
    "(function () { 'use strict'; try { 'abc'.x = 1; } catch (e) { print(e.name); } try { 'abc'.length = 1; } catch (e) { print(e.name); } try { 'abc'[0] = 'z'; } catch (e) { print(e.name); } \
     try { (5).x = 1; } catch (e) { print(e.name); } try { delete 'abc'[0]; } catch (e) { print(e.name); } try { delete 'abc'.length; } catch (e) { print(e.name); } print(delete 'abc'[5], delete (5).x); })();",
    "print(delete 'abc'[0], delete 'abc'.length, delete 'abc'.x, delete 'abc'[3]);",
    // `this`.
    "function f() { return this; } var o = {f: f, g() { return this === o; }, h: () => this === globalThis}; print(f() === globalThis, o.f() === o, o.g(), o.h(), (o.f)() === o, (0, o.f)() === globalThis, o['f']() === o);",
    "'use strict'; function f() { return this; } var o = {f}; print(f(), o.f() === o, (0, o.f)()); function g() { return typeof this; } print(g(), g.length, f.name, this === globalThis);",
    "function P() { this.gx = 1; } P(); print(gx, globalThis.gx); function S() { 'use strict'; return this; } print(S(), typeof new S());",
    "function T() { this.v = 7; this.get = () => this.v; this.inner = function () { return () => this; }; } var t = new T(); var g = t.get; print(g(), t.inner()() === t, (0, t.inner)()() === globalThis);",
    "var o = {v: 1, m() { return [() => () => this.v][0]()(); }, n() { var f = () => { var g = () => this; return g(); }; return f() === this; }}; print(o.m(), o.n());",
    "var f = () => this; var o = {f, g() { return f(); }}; print(o.f() === globalThis, o.g() === globalThis, this === globalThis, typeof this);",
    // `new`, prototypes and `instanceof`.
    "function P(x, y) { this.x = x; this.y = y; } P.prototype.sum = function () { return this.x + this.y; }; var p = new P(1, 2); \
     print(p.sum(), p instanceof P, p.constructor === P, P.prototype.constructor === P, typeof P.prototype, 'sum' in p, p.x, new P(3).y, new P().sum());",
    "function A() { this.a = 1; return {b: 2}; } function B() { this.a = 1; return 5; } function C() { return null; } function D() { return A; } var a = new A, b = new B(); \
     print(a.a, a.b, b.a, a instanceof A, b instanceof B, typeof new C(), new D() === A, new new D()().b);",
    "function A() {} A.prototype.v = 1; function B() {} B.prototype = new A(); B.prototype.w = 2; var b = new B; print(b.v, b.w, b instanceof A, b instanceof B, 'v' in b); \
     b.v = 10; print(b.v, A.prototype.v, new B().v); delete b.v; print(b.v, b.constructor === A);",
    "function F() {} var a = new F(); F.prototype = {z: 1}; var b = new F(); print(a instanceof F, b instanceof F, a.z, b.z, b.constructor === F); F.prototype = 5; var c = new F(); print(c.z, typeof c); \
     try { c instanceof F; } catch (e) { print(e.name); } print(1 instanceof F, null instanceof F);",
    "var base = {hi() { return 'hi ' + this.n; }, n: 'base'}; var o = {__proto__: base, n: 'o'}; var z = {__proto__: null}; var w = {__proto__: 5, '__proto__': base, ['__proto__']: 1}; \
     print(o.hi(), base.hi(), 'hi' in o, 'hi' in z, z.hi, w.n, typeof w.hi);",
    "var m = {f() {}}; try { new m.f(); } catch (e) { print(e.name); } try { new (() => 1)(); } catch (e) { print(e.name); } try { new 5; } catch (e) { print(e.name); } \
     try { new (void 0)(print('arg')); } catch (e) { print(e.name); } var g = {get x() { return 1; }}; try { new g.x(); } catch (e) { print(e.name); }",
    "function f(a, b) {} var g = (x) => x, h = function named() {}, anon = function () {}; print(f.length, f.name, g.length, g.name, h.name, anon.name, typeof f.prototype, g.prototype, f.prototype.constructor === f); \
     f.custom = 1; print(f.custom, 'custom' in f, delete f.custom, f.custom); f.name = 'x'; f.length = 9; print(f.name, f.length, delete f.name, f.name === '', delete f.prototype, 'prototype' in f);",
    "function f() {} f.prototype.a = 1; var saved = f.prototype; f.prototype = saved; (function () { 'use strict'; try { f.name = 'q'; } catch (e) { print(e.name); } })(); print(new f().a, typeof f, typeof new f, f instanceof f);",
    // Accessors.
    "var log = ''; var o = {_v: 1, get v() { log += 'g'; return this._v; }, set v(x) { log += 's'; this._v = x * 2; }}; o.v = 5; o.v += 1; o.v++; print(o.v, o._v, log); \
     var c = {__proto__: o}; c.v = 1; print(c._v, o._v, c.v, log);",
    "var o = {get x() { return 1; }}; o.x = 2; print(o.x); (function () { 'use strict'; try { o.x = 3; } catch (e) { print(e.name); } })(); var s = {set y(v) { this.got = v; }}; print(s.y, s.y = 4, s.got, 'y' in s);",
    "var p = {get g() { return this.tag; }, set g(v) { this.seen = v; }, tag: 'p'}; var o = {__proto__: p, tag: 'o'}; o.g = 1; print(o.g, p.g, o.seen, p.seen, 'g' in o, delete o.g, o.g);",
    "var o = {get a() { return 1; }, set a(v) {}}; print(delete o.a, o.a, 'a' in o); var q = {set b(v) {}, get b() { return 'both'; }}; print(q.b);",
    // Conversion through `valueOf` and `toString`.
    "var n = {valueOf() { return 42; }}, s = {toString() { return 'str'; }}, b = {valueOf() { return {}; }, toString() { return 7; }}; \
     print(n + 1, n * 2, s + 1, `${s}`, n < 50, s == 'str', n == 42, b + 1, -n, n > s, s + n, [n][0] - 2, n == n, n === n, s != 'str', +b, s);",
    "var bad = {valueOf() { return {}; }, toString() { return {}; }}; try { bad + 1; } catch (e) { print(e.name); } try { `${bad}`; } catch (e) { print(e.name); } print(1, bad, 2); try { bad < 1; } catch (e) { print(e.name); } bad == 1;",
    "var log = ''; function v(name, x) { return {valueOf() { log += name; return x; }}; } print(v('a', 1) + v('b', 2), v('c', 1) < v('d', 2), v('e', 2) > v('f', 1), v('g', 1) * v('h', 2), v('i', 3) == 3, 3 == v('j', 3), v('k', 'x') + 'y', log);",
    "var o = {valueOf: 5, toString() { return 'ts'; }}; print(o + 1, o * 1 !== o * 1); var t = {toString: null, valueOf() { return 'vo'; }}; print(`${t}`, t + ''); var u = {valueOf() { return 1; }, toString() { return '2'; }}; print(u + 1, `${u}`, u + '', u in {1: 0}, u in {2: 0});",
    // Order of evaluation and aliasing.
    "var log = []; function k(v) { log[log.length] = v; return v; } var o = {}; o[k('a')] = k('b'); o[k('c')] += k('d'); print(log.length, log[0], log[1], log[2], log[3], o.a, o.c);",
    "function f() { var o = {v: 1}, p = o; o.v = (o = {v: 5}, 9); return p.v + ',' + o.v; } print(f()); \
     function g() { var k = 'a', o = {a: 1, b: 2}; return o[k] + o[k = 'b'] + (o[k] = (k = 'a', 7)) + o.a + o.b; } print(g());",
    "function h() { var o = {f() { return this.n; }, n: 1}; return o.f((o = {n: 2}, 0)) + ',' + o.n; } print(h()); function i() { var o = {x: 1}; return o.x + (o = {x: 5}).x + o.x; } print(i());",
    "function f() { var o = {x: 1}, k = 'x'; o[k] += (k = 'y', 10); o[k] = (o = {y: 3}, 4); return o.x + ',' + o.y + ',' + k; } print(f()); function g(o) { o = o.next; o = o.next.v; return o; } print(g({next: {next: {v: 6}}}));",
    "function f(a) { var x = a.x++ + a.x++; a.x = a.x++; return x + ',' + a.x; } print(f({x: 1}), f({x: '3'}), f({}), f([]));",
    "var u; try { u[print('key')]; } catch (e) { print(e.name); } try { u[print('k2')] = print('v'); } catch (e) { print(e.name); } try { u.x = print('v2'); } catch (e) { print(e.name); } \
     try { u[{toString() { print('never'); }}] += 1; } catch (e) { print(e.name); } try { null[{toString() { print('never'); }}]; } catch (e) { print(e.name); }",
    // Errors.
    "try { null.x; } catch (e) { print(e.name, typeof e.message, typeof e); } try { undefined.x = 1; } catch (e) { print(e.name); } try { var u; u(); } catch (e) { print(e.name); } try { ({}).f(); } catch (e) { print(e.name); } \
     try { 1 in 2; } catch (e) { print(e.name); } try { ({}) instanceof 5; } catch (e) { print(e.name); } try { ({}) instanceof ({}); } catch (e) { print(e.name); } try { 'x' in 'xyz'; } catch (e) { print(e.name); } null[print('key')];",
    "try { nope; } catch (e) { print(e.name, 'name' in e, 'message' in e, e.name = 'Renamed', e.name); throw e; }",
    "var o = {get x() { throw {name: 'Mine', m: 1}; }}; try { o.x; } catch (e) { print(e.m); } var p = {valueOf() { throw 'v'; }}; try { p + 1; } catch (e) { print(e); } try { p < 1; } catch (e) { print(e); } \
     function deep(n) { return n ? {valueOf() { return deep(n - 1) + 1; }} * 1 : 0; } print(deep(50)); o.x;",
    "throw {name: 5};",
    "throw function name() {};",
    "throw {get name() { throw 1; }};",
    "throw {__proto__: {name: 'Inherited'}};",
    "throw [1, 2];",
    "(function () { 'use strict'; var a = []; delete a.length; })();",
    "(function () { 'use strict'; var o = {get x() { return 1; }}; print(delete o.x, delete o.x); undefined.x; })();",
    // Optional chains.
    "var o = {a: {b: 1, f() { return this.b; }}, z: null}; print(o?.a?.b, o.z?.b, o.q?.b.c.d, o.a.f?.(), o.a.g?.(), o.z?.[print('no')], o?.['a'].b, (o.z)?.b, o.a?.f(), o.a?.['f']()); o.a.b.c.d;",
    "var u, n = null, f = () => 'called'; print(u?.x, u?.[0], u?.(), n?.x.y.z(), f?.(), f?.().length, (u?.x).y);",
    "var c = 0, o = {get a() { c++; return {v: c}; }}; print(o?.a.v, o.a?.v, c, o.none?.[c++], c, o.a?.v?.x?.y, c);",
    // The global object.
    "var g1 = 1; print(globalThis.g1, 'g1' in globalThis, globalThis.globalThis === globalThis, this === globalThis); globalThis.g2 = 2; print(g2, typeof g3); g3 = 3; \
     print(globalThis.g3, delete globalThis.g3, typeof g3, delete globalThis.g1, typeof g1); function gf() {} print(typeof globalThis.gf, delete globalThis.gf, typeof gf);",
    "globalThis.undefined = 5; globalThis.NaN = 1; print(undefined, NaN, delete globalThis.NaN, delete globalThis.undefined, delete globalThis.Infinity, 'undefined' in globalThis, globalThis.Infinity);",
    "var x = 1; globalThis.x = 2; print(x); x = 3; print(globalThis.x, this.x, globalThis['x']); delete globalThis.x; try { x; } catch (e) { print(e.name); } globalThis.x = 4; print(x); x++; print(this.x);",
    "(function () { 'use strict'; globalThis.sx = 1; sx = 2; print(globalThis.sx); delete globalThis.sx; try { sx = 3; } catch (e) { print(e.name); } print(typeof sx, 'sx' in globalThis); })();",
    "print(typeof print, 'print' in globalThis, globalThis.print === print); var keep = print; print = 5; keep(print, typeof globalThis.print); delete globalThis.print; keep(typeof print);",
    // Work that moves the heap under live objects.
    "function node(v, next) { return {v, next}; } var list = null; for (var i = 0; i < 1500; i++) list = node(i, list); var sum = 0, n = 0; for (var p = list; p; p = p.next) { sum += p.v; n++; } print(sum, n);",
    "function Vec(x, y) { this.x = x; this.y = y; } Vec.prototype.add = function (o) { return new Vec(this.x + o.x, this.y + o.y); }; Vec.prototype.dot = function (o) { return this.x * o.x + this.y * o.y; }; \
     var v = new Vec(0, 0), one = new Vec(1, 2); for (var i = 0; i < 500; i++) v = v.add(one); print(v.x, v.y, v.dot(one), v instanceof Vec);",
    "function tree(d) { return d ? {l: tree(d - 1), r: tree(d - 1), d} : null; } function count(t) { return t ? 1 + count(t.l) + count(t.r) : 0; } var t = tree(8); print(count(t), t.l.r.d, t.l.l.l.l.l.l.l.l);",
    "var o = {}; for (var i = 0; i < 200; i++) o['k' + i] = 'v' + i; var s = ''; for (var i = 0; i < 200; i += 37) s += o['k' + i]; for (var i = 0; i < 200; i += 2) delete o['k' + i]; print(s, 'k0' in o, 'k1' in o, o.k199, o.k198);",
    "var words = []; for (var i = 0; i < 300; i++) words[i] = {w: 'w' + i % 7, n: i}; var counts = {}; for (var i = 0; i < words.length; i++) { var w = words[i].w; counts[w] = (counts[w] || 0) + 1; } print(counts.w0, counts.w6, counts.w7);",
    "var a = {b: function() { return this === a; }}; print((a.b)(), (a?.b)(), a.b?.(), (a.b)?.(), a?.b?.(), (a?.b)?.(), ((a.b))(), ((a?.b))?.()); \
     var n = null; print((n?.b)?.(), n?.b(), n?.b?.()); var k = 'b'; print((a[k])(), (a?.[k])(), (a?.[k])?.());",
];

#[test]
fn objects_answer_as_chrome_does() {
    as_chrome("OBJECTS", OBJECTS.iter().map(|p| (*p).to_owned()).collect());
}

// ---- lists of the library's part ----

/// `Object.fromEntries`, and with it how a function of the library goes through an iterable.
const OBJECT_FROM_ENTRIES: &[&str] = &[
    "t(() => Object.fromEntries([['a', 1], ['b', 2], ['a', 3], [0, 'z'], [Symbol('s'), 's']])); t(() => Object.fromEntries([])); t(() => Object.fromEntries(Object.entries({x: 1, y: [2]}))); var r = Object.fromEntries([['k', 1]]); print(a(r, 'k'), Object.getPrototypeOf(r) === Object.prototype); t(() => Object.fromEntries([{0: 'k', 1: 'v'}, [], ['only'], ['x', 1, 2]])); t(() => Object.fromEntries([[{toString() { return 'ts'; }}, 1], [-0, 2], [1.5, 3], [null, 4]])); r = Object.fromEntries([['__proto__', 5]]); print(Object.keys(r).join(), Object.getPrototypeOf(r) === Object.prototype); (function () { t(() => Object.fromEntries(arguments)); })(['q', 1]); t(() => Object.fromEntries([Object('kv')]));",
    "t(() => Object.fromEntries()); t(() => Object.fromEntries(undefined)); t(() => Object.fromEntries(null)); t(() => Object.fromEntries(5)); t(() => Object.fromEntries(true)); t(() => Object.fromEntries(-1.5)); t(() => Object.fromEntries({})); t(() => Object.fromEntries({a: 1})); t(() => Object.fromEntries(Symbol('i'))); t(() => Object.fromEntries(function f() {})); t(() => Object.fromEntries([1])); t(() => Object.fromEntries([null])); t(() => Object.fromEntries(['ab'])); t(() => Object.fromEntries([undefined])); t(() => Object.fromEntries([Symbol('z')])); t(() => Object.fromEntries([['a', 1], 5]));",
    "var I = x => ({[Symbol.iterator]() { return x; }}); t(() => Object.fromEntries({[Symbol.iterator]: 5})); t(() => Object.fromEntries({[Symbol.iterator]: null})); t(() => Object.fromEntries(I(5))); t(() => Object.fromEntries(I(undefined))); t(() => Object.fromEntries(I({}))); t(() => Object.fromEntries(I({next: 5}))); t(() => Object.fromEntries(I({next: {}}))); t(() => Object.fromEntries(I({next() { return 5; }}))); t(() => Object.fromEntries(I({next() { return null; }}))); t(() => Object.fromEntries(I({next() { return {done: 1}; }}))); t(() => Object.fromEntries(I({next() { throw 'n'; }, return() { print('no'); }})));",
    // When the iterator is closed, and what of closing counts.
    "var it = (v, ret) => { var n = 0; return {[Symbol.iterator]() { return {next() { return n++ < v.length ? {value: v[n - 1], done: false} : {done: true}; }, return: ret}; }}; }; var shut = () => { print('closed'); return {}; }; t(() => Object.fromEntries(it([['a', 1]], shut))); t(() => Object.fromEntries(it([5], shut))); t(() => Object.fromEntries(it([{get 0() { throw 'key'; }}], shut))); t(() => Object.fromEntries(it([{0: 'k', get 1() { throw 'value'; }}], shut))); t(() => Object.fromEntries(it([[{toString() { throw 'text'; }}, 1]], shut))); t(() => Object.fromEntries(it([5], () => { throw 'closing'; }))); t(() => Object.fromEntries(it([5], () => 5))); t(() => Object.fromEntries(it([5], 5))); t(() => Object.fromEntries(it([5], undefined)));",
    "var r = []; var e = k => ({get 0() { r.push('0' + k); return {toString() { r.push('text' + k); return k; }}; }, get 1() { r.push('1' + k); return k; }, get length() { r.push('length'); }, [Symbol.iterator]() { r.push('iterator'); }}); t(() => Object.fromEntries([e('a'), e('b')])); print(r.join()); r = []; var l = [['a', 1], ['b', 2]]; Object.defineProperty(l, 0, {get() { l.push(['late', 3]); return ['a', 'got']; }}); t(() => Object.fromEntries(l)); var A = Array.prototype[Symbol.iterator]; Array.prototype[Symbol.iterator] = function () { print('patched'); return A.call(this); }; t(() => Object.fromEntries([['p', 1]])); Array.prototype[Symbol.iterator] = A; var P = Object.getPrototypeOf([][Symbol.iterator]()); var n = P.next; P.next = function () { print('next'); return n.call(this); }; t(() => Object.fromEntries([['p', 1]])); P.next = n; t(() => Object.fromEntries([, ['a', 1]]));",
    "Object.defineProperty(Object.prototype, 'sk', {set(v) { print('never'); }, configurable: true}); t(() => Object.fromEntries([['sk', 1]]).sk); var o = Object.fromEntries(Object.entries({b: 1, a: 2, 2: 'x', 1: 'y'}).map(e => [e[0] + e[0], e[1]])); t(() => o); var big = []; for (var i = 0; i < 300; i++) big.push(['k' + i % 200, i]); o = Object.fromEntries(big); print(Object.keys(o).length, o.k0, o.k199, Object.keys(o)[5]);",
    // How a method that belongs to an iterator names what it was called on.
    "var n = Object.getPrototypeOf([].keys()).next; t(() => n.call({})); t(() => n.call()); t(() => n.call(5)); t(() => n.call('s')); t(() => n.call([])); t(() => n.call(Symbol('x'))); t(() => n.call(new Error('m'))); t(() => n.call(Object.create([].keys(), {constructor: {value: Object}}))); t(() => n.call(Object.keys)); t(() => n.call(Math)); t(() => n.call(Object('w')));",
    // It closes an iterator that failed by itself, too.
    "var c = (name, it) => { it.return = function () { print('closed', name, this === it); return {}; }; t(() => Object.fromEntries({[Symbol.iterator]() { return it; }})); }; c('no next', {}); c('next 5', {next: 5}); c('next getter', {get next() { throw 'getter'; }}); c('next throws', {next() { throw 'n'; }}); c('result 5', {next() { return 5; }}); c('done throws', {next() { return {get done() { throw 'd'; }}; }}); c('value throws', {next() { return {get value() { throw 'v'; }}; }}); c('done', {next() { return {done: true, get value() { throw 'v'; }}; }}); var bad = {next() { throw 'n'; }, get return() { print('asked'); throw 'r'; }}; t(() => Object.fromEntries({[Symbol.iterator]() { return bad; }}));",
    // A long string and a long symbol are shortened, each in its own way, and a string that is shown bare is not.
    r#"var L = n => { var s = ''; while (s.length < n) s += s.length % 7 ? s.length % 10 : '_'; return s; }; [100, 101, 128, 129, 400].forEach(n => { t(() => Object.fromEntries({[Symbol.iterator]: () => ({next: L(n)})})); t(() => Object.fromEntries({[Symbol.iterator]: L(n)})); t(() => Object.fromEntries([L(n)])); t(() => Object.fromEntries([Symbol(L(n))])); }); t(() => Object.fromEntries([Symbol('\u0100' + L(299))])); print(Symbol(L(300)).toString().length);"#,
];

#[test]
fn object_from_entries_answers_as_chrome_does() {
    as_chrome("OBJECT_FROM_ENTRIES", showing(OBJECT_FROM_ENTRIES));
}
