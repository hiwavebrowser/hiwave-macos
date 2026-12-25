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

/// `Object.keys`, `values` and `entries`: the order, and a getter that changes the object under way.
const OBJECT_LISTS: &[&str] = &[
    // What keys, values and entries give for every kind of argument.
    "var s = Symbol('s'); var o = {b: 1, 2: 'two', a: 2, 1: 'one', [s]: 3, '-1': 4, '01': 5, 4294967294: 6, 4294967295: 7, 1.5: 8}; t(() => Object.keys(o)); t(() => Object.values(o)); t(() => Object.entries(o)); t(() => Object.getOwnPropertyNames(o)); t(() => Object.getOwnPropertySymbols(o));",
    "t(() => Object.entries('ab')); t(() => Object.values('')); t(() => Object.entries(5)); t(() => Object.values(true)); t(() => Object.keys(Symbol('x'))); t(() => Object.entries([5, , 'x'])); t(() => Object.values(function () {})); t(() => Object.entries(class { static a = 1; static m() {} })); t(() => Object.entries()); t(() => Object.entries(null)); t(() => Object.values(undefined)); t(() => Object.keys(null)); t(() => Object.keys());",
    "var u = Object.create(null); u.z = 1; u[0] = 2; t(() => Object.entries(u)); t(() => Object.values(u)); var c = Object.create({up: 1}, {in: {value: 2, enumerable: true}, hid: {value: 3}}); t(() => Object.entries(c)); t(() => Object.values(Object.freeze({a: 1}))); t(() => Object.entries(Object.seal([1]))); var r = Object.entries({a: 1}); print(a(r, 0), a(r[0], 0), a(r, 'length'), Object.isExtensible(r), Object.getPrototypeOf(r[0]) === Array.prototype); r[0][1] = 9; t(() => r);",
    "var s = Object('hi'); s.x = 1; s[5] = 'five'; t(() => Object.entries(s)); t(() => Object.keys(s)); t(() => Object.getOwnPropertyNames(s)); var l = [1, 2]; l.x = 3; l[-1] = 4; Object.defineProperty(l, 0, {enumerable: false}); t(() => Object.entries(l)); t(() => Object.values(l)); (function (x, y) { x = 9; arguments.z = 1; t(() => Object.entries(arguments)); })(1, 2, 3);",
    // Getters run in order, and see and change the object under way.
    "var r = []; var o = {get a() { r.push('a'); return 1; }, get b() { r.push('b'); return 2; }}; Object.defineProperty(o, 'h', {get: function () { r.push('h'); }, enumerable: false}); t(() => Object.values(o)); t(() => Object.entries(o)); t(() => Object.keys(o)); t(() => r);",
    "var f = () => ({get a() { delete this.b; this.z = 1; return 1; }, b: 2, c: 3}); t(() => Object.values(f())); t(() => Object.entries(f())); f = () => ({get a() { this.c = 'new'; return 1; }, b: 2, c: 3}); t(() => Object.entries(f())); f = () => ({get a() { Object.defineProperty(this, 'c', {enumerable: false}); return 1; }, b: 2, c: 3}); t(() => Object.values(f())); t(() => Object.entries(f()));",
    "var o = {get a() { Object.defineProperty(this, 'b', {enumerable: true}); return 1; }, c: 3}; Object.defineProperty(o, 'b', {value: 2, enumerable: false, configurable: true}); t(() => Object.values(o)); t(() => Object.values(o)); o = {get a() { delete this.b; this.b = 'again'; return 1; }, b: 2, c: 3}; t(() => Object.entries(o)); t(() => Object.entries(o)); o = {get a() { Object.setPrototypeOf(this, {b: 'up'}); delete this.b; return 1; }, b: 2}; t(() => Object.values(o));",
    "var o = {x: 1, get a() { Object.defineProperty(this, 'c', {get: function () { return 'made'; }}); return 1; }, c: 3, get d() { throw 'd'; }, get e() { print('never'); }}; t(() => Object.values(o)); delete o.d; o = {get a() { return this.b; }, b: 2, get c() { throw new RangeError('c'); }}; t(() => Object.entries(o)); t(() => Object.keys(o)); var p = {__proto__: null, get self() { return this === p; }}; t(() => Object.values(p));",
    "var l = [1, 2, 3, 4]; Object.defineProperty(l, 1, {get: function () { l.length = 3; l[2] = 'c'; return 'g'; }, enumerable: true, configurable: true}); t(() => Object.values(l)); l = [1, 2]; Object.defineProperty(l, 0, {get: function () { l.push(5); return 'g'; }, enumerable: true}); t(() => Object.entries(l)); t(() => Object.entries(l));",
    // A setter on the prototypes of the results is not asked.
    "Object.defineProperty(Array.prototype, 0, {set: function () { print('set 0'); }, configurable: true}); Object.defineProperty(Array.prototype, 1, {set: function () { print('set 1'); }, configurable: true}); var r = Object.entries({a: 1, b: 2}); print(r.length, r[0].length, r[1][0], r[1][1], Object.keys({q: 1})[0], Object.values({q: 7})[0]); delete Array.prototype[0]; delete Array.prototype[1];",
    // Many keys, keys deleted and put back, integer keys among names.
    "var o = {}; for (var i = 0; i < 60; i++) o['k' + i] = i; for (i = 0; i < 60; i += 3) delete o['k' + i]; o.k0 = 'back'; o[7] = 'seven'; o[3] = 'three'; print(Object.keys(o).join()); print(Object.values(o).join()); print(Object.entries(o).join('|')); var b = {}; for (i = 1200; i > 0; i--) b['x' + i % 1200] = i; print(Object.keys(b).length, Object.keys(b)[1], Object.values(b)[1199], Object.entries(b)[600].join());",
    "class P { #hid = 1; pub = 2; static s = 3; get g() { return 4; } constructor() { this.own = 5; } } t(() => Object.entries(new P())); class Q extends P { pub = 'q'; ['c' + 1] = 6; } t(() => Object.entries(new Q())); t(() => Object.getOwnPropertyNames(P)); t(() => Object.getOwnPropertyNames(P.prototype)); t(() => Object.keys(P.prototype));",
];

#[test]
fn the_lists_of_an_object_answer_as_chrome_does() {
    as_chrome("OBJECT_LISTS", showing(OBJECT_LISTS));
}

/// `Object.assign`.
const OBJECT_ASSIGN: &[&str] = &[
    "var s = Symbol('s'); var o = Object.assign({z: 0}, {b: 1, [s]: 2, a: 3, 1: 4, 0: 5}, null, undefined, 7, true, 'xy', Symbol('n'), [8]); t(() => o); t(() => Object.keys(o)); t(() => Object.assign({}, Object.create({up: 1}))); t(() => Object.assign([1, 2, 3], [4, 5])); t(() => Object.assign({}, 'ab', ['c'])); t(() => Object.assign({a: 1}));",
    "t(() => Object.assign()); t(() => Object.assign(null)); t(() => Object.assign(undefined, {a: 1})); t(() => typeof Object.assign(5, {a: 1})); t(() => Object.assign(5, {a: 1}).a); t(() => Object.assign('ab', {x: 1}).x); var o = {}; t(() => Object.assign(o, o) === o);",
    // Reads and writes alternate, key by key; symbols come last.
    "var r = []; var s = Symbol('s'); var from = {}; ['b', 'a', 1, s].forEach(k => Object.defineProperty(from, k, {get: function () { r.push('get ' + q(k)); return k; }, enumerable: true})); var to = {}; ['b', 'a', 1, s].forEach(k => Object.defineProperty(to, k, {set: function (v) { r.push('set ' + q(k) + ' ' + q(v)); }, enumerable: true})); Object.assign(to, from); print(r.join('; '));",
    "var from = {get a() { delete this.b; this.c = 'late'; this.d = 'new'; return 1; }, b: 2, c: 3}; t(() => Object.assign({}, from)); from = {get a() { Object.defineProperty(this, 'b', {enumerable: false}); return 1; }, b: 2, c: 3}; t(() => Object.assign({}, from)); var to = {set a(v) { from.b = 'changed'; }}; from = {a: 1, b: 2}; t(() => { Object.assign(to, from); return to.b; }); var me = {get a() { me.c = 3; return 1; }, b: 2}; t(() => { try { Object.assign(me, me); } catch (e) { return [e.name, Object.keys(me)]; } });",
    // The half that was copied before the throw stays.
    "var to = {}; t(() => Object.assign(to, {a: 1, get b() { throw 'b'; }, c: 3})); t(() => to); to = {a: 0, set b(v) { throw 'set b'; }}; t(() => Object.assign(to, {a: 1, b: 2, c: 3})); t(() => to.c); to = Object.freeze({}); t(() => { try { Object.assign(to, {a: 1}); } catch (e) { return e.name; } }); to = Object.defineProperty({}, 'x', {value: 1}); t(() => { try { Object.assign(to, {w: 1, x: 2, y: 3}); } catch (e) { return [e.name, to.w, to.y]; } });",
    "t(() => Object.assign({}, {['__proto__']: {x: 1}}).x); t(() => Object.keys(Object.assign({}, {['__proto__']: {x: 1}}))); t(() => Object.assign({__proto__: {set p(v) { print('inherited', v); }}}, {p: 1})); t(() => Object.assign({__proto__: Object.freeze({q: 1})}, {r: 1}).r); t(() => { try { return Object.assign({__proto__: Object.freeze({q: 1})}, {q: 2}); } catch (e) { return e.name; } }); t(() => Object.assign([], {length: 3}).length); t(() => Object.assign([1, 2, 3], {length: 1})); t(() => { try { Object.assign([], {length: -1}); } catch (e) { return e.name; } }); t(() => Object.assign([], {5: 1}).length);",
    "var a1 = {}; for (var i = 0; i < 40; i++) a1['p' + i] = i; var b1 = Object.assign({}, a1); print(Object.keys(b1).join() === Object.keys(a1).join(), Object.values(b1).join()); b1.p3 = 'x'; print(a1.p3); t(() => Object.assign({p1: 'old', n: 1}, {p1: 'new', p2: 2})); t(() => Object.assign(Object.create(null), {a: undefined, b: null})); class C { x = 1; #y = 2; m() {} } t(() => Object.assign({}, new C())); (function () { t(() => Object.assign({}, arguments)); })(1, 2);",
];

#[test]
fn object_assign_answers_as_chrome_does() {
    as_chrome("OBJECT_ASSIGN", showing(OBJECT_ASSIGN));
}

/// What the functions of `Object` say when they refuse.
const OBJECT_MESSAGES: &[&str] = &[
    "t(() => Object.create()); t(() => Object.create(5)); t(() => Object.create('s')); t(() => Object.create(true)); t(() => Object.create(Symbol('d'))); t(() => Object.create(-0)); t(() => Object.create({}, null)); t(() => Object.create({}, {a: 1})); t(() => Object.create({}, {a: undefined})); t(() => Object.create({}, {a: 's'})); t(() => Object.create({}, 5)); t(() => Object.create({}, 'ab')); t(() => Object.create({}, {a: null}));",
    "t(() => Object.defineProperty()); t(() => Object.defineProperty(1, 'a', {})); t(() => Object.defineProperty(null, 'a', {})); t(() => Object.defineProperty({})); t(() => Object.defineProperty({}, 'a')); t(() => Object.defineProperty({}, 'a', 1)); t(() => Object.defineProperty({}, 'a', 'text')); t(() => Object.defineProperty({}, 'a', null)); t(() => Object.defineProperty({}, 'a', Symbol('s'))); t(() => Object.defineProperties()); t(() => Object.defineProperties(1, {})); t(() => Object.defineProperties({})); t(() => Object.defineProperties({}, null)); t(() => Object.defineProperties({}, {a: true}));",
    "t(() => Object.defineProperty({}, 'a', {get: 1})); t(() => Object.defineProperty({}, 'a', {get: null})); t(() => Object.defineProperty({}, 'a', {get: 'g'})); t(() => Object.defineProperty({}, 'a', {get: {}})); t(() => Object.defineProperty({}, 'a', {get: []})); t(() => Object.defineProperty({}, 'a', {get: [1, 2]})); t(() => Object.defineProperty({}, 'a', {set: 2})); t(() => Object.defineProperty({}, 'a', {set: Symbol('q')})); t(() => Object.defineProperty({}, 'a', {set: {}})); t(() => Object.defineProperty({}, 'a', {get: undefined, set: undefined})); t(() => a(Object.defineProperty({}, 'a', {get: undefined}), 'a'));",
    "t(() => Object.defineProperty({}, 'a', {get: function () {}, value: 1})); t(() => Object.defineProperty({}, 'a', {set: function () {}, writable: false})); t(() => Object.defineProperty({}, 'a', {get: undefined, value: undefined})); t(() => Object.defineProperty({}, 'a', {__proto__: null, get() {}, value: 1})); t(() => Object.defineProperty({}, 'a', Object.assign([], {get() {}, value: 1}))); t(() => Object.defineProperty({}, 'a', {get: 1, value: 1}));",
    // Which refusal it is: not extensible, or a property that cannot change.
    "var o = Object.defineProperty({}, 'x', {value: 1}); t(() => Object.defineProperty(o, 'x', {value: 2})); t(() => Object.defineProperty(o, 'x', {get: function () {}})); t(() => Object.defineProperty(o, 'x', {enumerable: true})); t(() => Object.defineProperty(o, 'x', {value: 1}) === o); var s = Symbol('sym'); Object.defineProperty(o, s, {value: 1}); t(() => Object.defineProperty(o, s, {value: 2})); Object.defineProperty(o, 7, {value: 1}); t(() => Object.defineProperty(o, 7, {value: 2})); Object.preventExtensions(o); t(() => Object.defineProperty(o, 'y', {value: 1})); t(() => Object.defineProperty(o, 5, {value: 1})); t(() => Object.defineProperty(o, Symbol('n'), {value: 1})); t(() => Object.defineProperty(o, Symbol(), {value: 1})); t(() => Object.defineProperties(o, {x: {value: 1}, z: {}})); t(() => Object.defineProperty(o, '', {}));",
    "var l = Object.freeze([1]); t(() => Object.defineProperty(l, 0, {value: 2})); t(() => Object.defineProperty(l, 1, {value: 2})); t(() => Object.defineProperty(l, 'length', {value: 0})); t(() => Object.defineProperty(l, 'x', {value: 0})); l = [1, 2, 3]; t(() => Object.defineProperty(l, 'length', {get: function () {}})); t(() => Object.defineProperty(l, 'length', {value: -1})); t(() => Object.defineProperty(l, 'length', {value: 1.5})); t(() => Object.defineProperty(l, 'length', {value: 'x', configurable: true})); t(() => Object.defineProperty(l, 'length', {configurable: true})); Object.defineProperty(l, 'length', {writable: false}); t(() => Object.defineProperty(l, 3, {value: 4})); t(() => Object.defineProperty(l, 'length', {writable: true})); l = [1, 2, 3]; Object.defineProperty(l, 1, {configurable: false}); t(() => Object.defineProperty(l, 'length', {value: 0})); t(() => l);",
    "var s = Object('ab'); t(() => Object.defineProperty(s, 0, {value: 'x'})); t(() => Object.defineProperty(s, 'length', {value: 3})); t(() => Object.defineProperty(s, 0, {value: 'a'}) === s); t(() => Object.defineProperty(s, 2, {value: 'c'})[2]); t(() => Object.defineProperty(function f() {}, 'prototype', {enumerable: true})); t(() => Object.defineProperty(class K {}, 'prototype', {value: 1})); t(() => a(Object.defineProperty(function f() {}, 'prototype', {value: 1}), 'prototype'));",
    "t(() => Object.setPrototypeOf()); t(() => Object.setPrototypeOf(null, {})); t(() => Object.setPrototypeOf(undefined)); t(() => Object.setPrototypeOf({})); t(() => Object.setPrototypeOf({}, 5)); t(() => Object.setPrototypeOf({}, 'p')); t(() => Object.setPrototypeOf(5, 'p')); t(() => Object.setPrototypeOf(5, {})); t(() => Object.setPrototypeOf({}, Symbol('w'))); t(() => Object.setPrototypeOf(null, 5));",
    "var o = Object.preventExtensions({}); t(() => Object.setPrototypeOf(o, {})); t(() => Object.setPrototypeOf(o, Object.prototype) === o); t(() => Object.setPrototypeOf(Object.freeze([]), {})); var x = {}, y = {__proto__: x}; t(() => Object.setPrototypeOf(x, y)); t(() => Object.setPrototypeOf(x, x)); t(() => { x.__proto__ = y; }); t(() => { o.__proto__ = {}; }); t(() => Object.setPrototypeOf(Object.prototype, {})); t(() => { Object.prototype.__proto__ = {}; }); t(() => Object.setPrototypeOf(Object.freeze(Object.create(null)), {}));",
    "var P = Object.getOwnPropertyDescriptor(Object.prototype, '__proto__'); t(() => P.get.call(null)); t(() => P.get.call(undefined)); t(() => P.get()); t(() => P.set.call(null, {})); t(() => P.set.call(undefined, 5)); t(() => P.set.call(5, {})); t(() => P.set.call({}, 5)); t(() => P.set.call({})); t(() => P.get.call(true) === Boolean.prototype); print(P.get.name, P.get.length, P.set.name, P.set.length);",
    "var M = ['keys', 'values', 'entries', 'getOwnPropertyNames', 'getOwnPropertySymbols', 'getOwnPropertyDescriptor', 'getOwnPropertyDescriptors', 'getPrototypeOf', 'hasOwn', 'assign', 'freeze', 'seal', 'isFrozen', 'isSealed', 'isExtensible', 'preventExtensions', 'is']; M.forEach(m => { t(() => Object[m](null)); t(() => Object[m]()); });",
    "var M = ['hasOwnProperty', 'isPrototypeOf', 'propertyIsEnumerable', 'toString', 'toLocaleString', 'valueOf']; M.forEach(m => { t(() => Object.prototype[m].call(null, {})); t(() => Object.prototype[m].call(undefined, 'a')); }); t(() => Object.prototype.isPrototypeOf.call(null, 5)); t(() => Object.prototype.hasOwnProperty.call(null, {toString() { throw 'key'; }})); t(() => Object.prototype.toLocaleString.call({toString: 5})); t(() => Object.prototype.toLocaleString.call({toString: undefined})); t(() => Object.prototype.toLocaleString.call({__proto__: null}));",
    // What each function is.
    "print(Object.getOwnPropertyNames(Object).join()); print(Object.getOwnPropertyNames(Object.prototype).join()); print(Object.getOwnPropertySymbols(Object).length, Object.getOwnPropertySymbols(Object.prototype).length); Object.getOwnPropertyNames(Object).forEach(k => { if (k === 'fromEntries' || k === 'groupBy') return; var f = Object[k]; if (typeof f === 'function') print(k, f.name, f.length, a(f, 'name'), a(f, 'length'), Object.getOwnPropertyNames(f).join(), 'prototype' in f); }); ['assign', 'entries'].forEach(k => { var p = Object.getOwnPropertyDescriptor(Object, k); print(k, p.writable, p.enumerable, p.configurable); }); ['entries', 'keys'].forEach(k => { try { new Object[k]([]); } catch (e) { print(k, e.name); } }); print(w(Object, 'prototype'));",
];

#[test]
fn object_refuses_as_chrome_does() {
    as_chrome("OBJECT_MESSAGES", showing(OBJECT_MESSAGES));
}

/// `__defineGetter__` and the three like it.
const OBJECT_LEGACY: &[&str] = &[
    "var P = Object.prototype; ['__defineGetter__', '__defineSetter__', '__lookupGetter__', '__lookupSetter__'].forEach(k => { var f = P[k], p = Object.getOwnPropertyDescriptor(P, k); print(f.name, f.length, p.writable, p.enumerable, p.configurable, 'prototype' in f); try { new f(); } catch (e) { print(e.name); } });",
    "var o = {}; t(() => o.__defineGetter__('x', function () { return 5; })); print(o.x); t(() => { var p = Object.getOwnPropertyDescriptor(o, 'x'); return [typeof p.get, p.set, p.enumerable, p.configurable]; }); t(() => o.__defineSetter__('x', function (v) { this.y = v; })); o.x = 6; print(o.x, o.y); t(() => { var p = Object.getOwnPropertyDescriptor(o, 'x'); return [typeof p.get, typeof p.set]; }); t(() => Object.keys(o)); o = {d: 1}; o.__defineSetter__('d', function () {}); print(o.d, Object.getOwnPropertyDescriptor(o, 'd').get);",
    "t(() => ({}).__defineGetter__('x')); t(() => ({}).__defineGetter__('x', 5)); t(() => ({}).__defineSetter__('x', {})); t(() => ({}).__defineGetter__()); t(() => Object.prototype.__defineGetter__.call(null, 'x', function () {})); t(() => Object.prototype.__defineSetter__.call(undefined, 'x', 1)); t(() => Object.prototype.__defineGetter__.call(5, 'x', function () {})); t(() => ({}).__defineGetter__({toString() { throw 'key'; }}, 5)); t(() => ({}).__defineGetter__({toString() { throw 'key'; }}, function () {}));",
    "t(() => Object.freeze({}).__defineGetter__('x', function () {})); t(() => Object.freeze({x: 1}).__defineGetter__('x', function () {})); t(() => Object.freeze({x: 1}).__defineSetter__('x', function () {})); t(() => Object.defineProperty({}, 'k', {value: 1}).__defineGetter__('k', function () {})); t(() => [].__defineGetter__('length', function () {})); var s = Symbol('s'); var o = {}; o.__defineGetter__(s, function () { return 's'; }); o.__defineGetter__(3, function () { return 'three'; }); print(o[s], o[3]);",
    "function g() {} function u(v) {} var o = {get a() { return 1; }, set b(v) {}, c: 3}; Object.defineProperty(o, 'g', {get: g, set: u}); var d = Object.create(o); print(d.__lookupGetter__('g') === g, d.__lookupSetter__('g') === u); t(() => [typeof d.__lookupGetter__('a'), d.__lookupSetter__('a'), d.__lookupGetter__('b'), typeof d.__lookupSetter__('b'), d.__lookupGetter__('c'), d.__lookupSetter__('c'), d.__lookupGetter__('none'), d.__lookupGetter__()]); Object.defineProperty(d, 'g', {value: 1}); t(() => d.__lookupGetter__('g')); t(() => typeof d.__lookupGetter__('__proto__')); t(() => 'ab'.__lookupGetter__(0)); t(() => [].__lookupGetter__('length')); t(() => Object.prototype.__lookupGetter__.call(null, 'x')); t(() => Object.prototype.__lookupSetter__.call(undefined, {toString() { throw 'key'; }})); t(() => ({}).__lookupGetter__({toString() { throw 'key'; }})); t(() => Object.prototype.__lookupGetter__.call(5, 'a'));",
    "t(() => Object.keys(Object.getOwnPropertyDescriptors(Object.prototype)).join()); t(() => { var n = 0; for (var k in {}) n++; return n; }); t(() => Object.prototype.__lookupGetter__('__proto__') === Object.getOwnPropertyDescriptor(Object.prototype, '__proto__').get);",
];

#[test]
fn the_legacy_accessor_functions_answer_as_chrome_does() {
    as_chrome("OBJECT_LEGACY", showing(OBJECT_LEGACY));
}

/// Freezing, sealing and preventing extensions.
const OBJECT_INTEGRITY: &[&str] = &[
    "var r = Object.freeze({a: 1, get b() { return 2; }, set b(v) {}, 3: 4, [Symbol('s')]: 5}); Object.getOwnPropertyNames(r).forEach(k => print(k, a(r, k))); t(() => a(r, Object.getOwnPropertySymbols(r)[0])); print(Object.isFrozen(r), Object.isSealed(r), Object.isExtensible(r)); r = Object.seal({a: 1, get b() { return 2; }}); print(a(r, 'a'), a(r, 'b'), Object.isFrozen(r), Object.isSealed(r)); r.a = 2; print(r.a, delete r.a); r = Object.preventExtensions({a: 1}); r.b = 1; print(a(r, 'a'), 'b' in r, Object.isSealed(r)); delete r.a; print(Object.isFrozen(r), Object.isSealed(r));",
    "t(() => Object.freeze(5)); t(() => Object.freeze('s')); t(() => Object.freeze()); t(() => Object.seal(null)); t(() => Object.preventExtensions(Symbol('p'))); print(Object.isFrozen(5), Object.isSealed('s'), Object.isExtensible(5), Object.isFrozen(), Object.isFrozen({}), Object.isFrozen([]), Object.isFrozen(Object.preventExtensions([])), Object.isFrozen(Object.freeze([1])), Object.isFrozen(Object('')), Object.isFrozen(Object.preventExtensions(Object('ab'))), Object.isFrozen(Object.preventExtensions(function () {})));",
    "(function () { 'use strict'; var o = Object.freeze({x: 1, get g() { return 1; }}); ['x', 'y', 'g'].forEach(k => { try { o[k] = 2; print('no'); } catch (e) { print(k, e.name); } }); try { delete o.x; } catch (e) { print(e.name); } var l = Object.freeze([1, 2]); try { l.push(3); } catch (e) { print(e.name); } try { l.length = 0; } catch (e) { print(e.name); } try { l[0] = 5; } catch (e) { print(e.name); } t(() => l); class F { #p = 1; constructor() { Object.freeze(this); } bump() { return ++this.#p; } } var f = new F(); print(f.bump(), f.bump()); })();",
    // An arguments object's elements let go of the parameters.
    "function f(x, y) { Object.freeze(arguments); x = 9; return [arguments[0], x]; } t(() => f(1, 2)); function g(x) { Object.seal(arguments); x = 9; return [arguments[0], x]; } t(() => g(1)); function h(x) { Object.defineProperty(arguments, 0, {writable: false}); x = 9; return arguments[0]; } t(() => h(1)); function i(x) { Object.defineProperty(arguments, 0, {value: 7}); return x; } t(() => i(1)); function j(x) { return Object.isFrozen(Object.freeze(arguments)); } t(() => j(1));",
    // Whether an array's length can be written does not count, nor whether a function's own prototype can.
    "var N = o => [Object.isFrozen(Object.preventExtensions(o)), Object.isSealed(o)].join(); var fix = (l, k) => Object.defineProperty(l, k, {writable: false, configurable: false}); print('empty', N([])); print('holes', N([, ,])); print('one', N([1])); print('fixed', N(fix([1], 0))); print('fixed two', N(fix(fix([1, 2], 0), 1))); print('sealed el', N(Object.defineProperty([1], 0, {configurable: false}))); print('ro length', N(Object.defineProperty([], 'length', {writable: false}))); print('named', N(Object.assign([], {x: 1}))); print('fixed named', N(fix(Object.assign([], {x: 1}), 'x'))); print('accessor el', N(Object.defineProperty([], 0, {get() {}}))); var l = []; for (var i = 0; i < 3000; i++) l['p' + i] = i; for (i = 0; i < 3000; i++) delete l['p' + i]; print('slow', N(l)); l = []; l[100000] = 1; delete l[100000]; print('dict', N(l)); print('long', N(new Array(5))); l = [1, 2]; l.length = 0; print('emptied', N(l)); print('sealed', Object.isFrozen(Object.seal([])), Object.isFrozen(Object.seal([1])), Object.isFrozen(Object.seal([,]))); l = Object.preventExtensions([]); l.length = 5; print(l.length, Object.isFrozen(l)); class A extends Array {} print('sub', N(new A()));",
    "var N = o => [Object.isFrozen(Object.preventExtensions(o)), Object.isSealed(o)].join(); function bare(f) { delete f.length; delete f.name; return f; } print('sloppy', N(bare(function () {}))); print('strict', N(bare(function () { 'use strict'; }))); print('arrow', N(bare(() => {}))); print('ro', N(Object.defineProperty(bare(function () {}), 'prototype', {writable: false}))); print('assigned', N((f => { f.prototype = 5; return f; })(bare(function () {})))); print('read', N((f => { f.prototype; return f; })(bare(function () {})))); print('method', N(bare({m() {}}.m))); print('bound', N(bare(function () {}.bind()))); print('native', N(bare(Object.keys))); (function () { print('args', N(arguments)); })(); (function () { delete arguments.length; delete arguments.callee; delete arguments[Symbol.iterator]; print('bare args', N(arguments)); })(); print('string', N(Object('')), N(Object('a'))); print('error', N(new Error())); print('object', N({}), N(fix({a: 1}))); function fix(o) { return Object.defineProperty(o, 'a', {writable: false, configurable: false}); }",
];

#[test]
fn frozen_and_sealed_objects_answer_as_chrome_does() {
    as_chrome("OBJECT_INTEGRITY", showing(OBJECT_INTEGRITY));
}

/// How a message names a value.
const OBJECT_SHOWN: &[&str] = &[
    // How a value is named in a message: no code of the program runs for it.
    "var m = v => { try { Object.defineProperty({}, 'a', {get: v}); print('none'); } catch (e) { print(e.message); } }; m(Object.prototype); m(Array.prototype); m(Math); m(Symbol.prototype); m(Object('str')); m(Object(5)); m(Object(-0)); m(Object(true)); m(Object(Symbol('b'))); m((function () { return arguments; })(1)); m([1, 2]); m([]);",
    "var m = v => { try { Object.defineProperty({}, 'a', {get: v}); print('none'); } catch (e) { print(e.message); } }; m(NaN); m(1e21); m(-0); m(0); m(1.5); m(-7); m(1e-7); m(Infinity); m(true); m(false); m(null); m(''); m('text'); m(Symbol('d')); m(Symbol()); m(Symbol.iterator);",
    "var m = v => { try { Object.defineProperty({}, 'a', {get: v}); print('none'); } catch (e) { print(e.message); } }; var T = Symbol.toStringTag; m({[T]: 'Tag'}); m({[T]: 5}); m({get [T]() { print('ran'); return 'G'; }}); m({constructor: 5}); m({constructor: {name: 'obj'}}); m({get constructor() { print('ran'); }}); m({__proto__: null, constructor: function Nul() {}}); m({toString() { print('ran'); return 'ts'; }}); m({toString: null}); m({toString: Object.prototype.toString}); m({get toString() { print('ran'); }}); m({__proto__: {toString() { return 'x'; }}}); m({__proto__: null, toString: Object.prototype.toString}); m({__proto__: null, toString: Object.prototype.toString, constructor: Boolean}); m({__proto__: null, [T]: 'T'}); m({__proto__: null, get [T]() { print('ran'); }}); m({__proto__: []}); m({__proto__: {__proto__: null}}); m(Object.assign([1], {[T]: 'Lt'})); m(Object.assign([1], {[T]: 5})); m(Object.assign([1], {toString: Object.prototype.toString}));",
    "var m = v => { try { Object.defineProperty({}, 'a', {get: v}); print('none'); } catch (e) { print(e.message); } }; class K { constructor() { this.constructor = 1; } } m(new K()); m({constructor: Object.keys}); m({constructor: Function.prototype}); m({constructor: Array}); m({constructor: Object.getOwnPropertyDescriptor(Object.prototype, '__proto__').get}); var f = Object.values; Object.defineProperty(f, 'name', {value: 'renamed'}); m({constructor: f}); m(Object.keys); m(Function.prototype); m(f); function F() {} F.prototype = {}; m(new F()); m(Object.create(F.prototype));",
    "var m = v => { try { Object.defineProperty({}, 'a', {get: v}); print('none'); } catch (e) { print(e.message); } }; delete Object.prototype.constructor; m({}); m({x: 1}); m(Object.create({})); Object.prototype.toString = function () { return 'patched'; }; m({constructor: function C() {}}); m([]); m(new Error('e')); Array.prototype.toString = null; m([1]); Object.prototype[Symbol.toStringTag] = 'All'; m({}); m([]);",
    // An error is named by its own name and message, as far as they are strings.
    "var m = v => { try { Object.defineProperty({}, 'a', {get: v}); print('none'); } catch (e) { print(e.message); } }; m(new Error('hm')); m(new TypeError('tm')); m(Error.prototype); m(TypeError.prototype); m(new Error()); var e = new Error('a'); e.name = ''; m(e); e = new Error('a'); e.message = 5; m(e); e = new Error('a'); e.name = undefined; m(e); e = new Error(''); e.name = 'Q'; m(e); e = new Error('a'); Object.defineProperty(e, 'name', {get() { print('ran'); return 'g'; }}); m(e); e = new Error('z'); e.toString = function () { return 'own'; }; m(e); m(Object.create(new Error('p'))); class My extends Error {} m(new My('mine')); m(Object.setPrototypeOf(new Error('np'), null)); e = new Error('a'); e.name = Symbol('sy'); m(e); m({toString: Error.prototype.toString}); m({toString: Error.prototype.toString, name: 'N', message: 'M'}); m(Object.create(Error.prototype)); m({name: 'n', message: 'm'});",
    // An array, by the `toString` it would be asked for, and by tags.
    "var m = v => { try { Object.defineProperty({}, 'a', {get: v}); print('none'); } catch (e) { print(e.message); } }; var T = Symbol.toStringTag, A = Array.prototype, was = A.toString, x = [-1]; x[T] = 'T'; m(x); A[T] = 'U'; m([-1]); delete A[T]; Object.prototype[T] = 'V'; m([-1]); m({}); m(5); delete Object.prototype[T]; x = [-1]; x.toString = Object.prototype.toString; x.valueOf = () => print('ran'); m(x); x = [1]; x.toString = function () { print('ran'); return 'mine'; }; m(x); x = [2]; Object.setPrototypeOf(x, null); m(x); A.toString = Error.prototype.toString; m([1]); x = [1]; x.name = 'N'; x.message = 'm'; m(x); A.toString = Symbol.prototype.toString; m([1]); A.toString = 5; m([1]); delete A.toString; m([1]); A.toString = was; m([1]);",
];

#[test]
fn a_message_names_a_value_as_chrome_does() {
    as_chrome("OBJECT_SHOWN", showing(OBJECT_SHOWN));
}

/// An object named after its constructor.
const OBJECT_CLASS_NAMES: &[&str] = &[
    // How a value is named in a message: no code of the program runs for it.
    "var m = v => { try { Object.defineProperty({}, 'a', {get: v}); print('none'); } catch (e) { print(e.message); } }; class K {} class L extends K {} m(new K()); m(new L()); m(Object.create(K.prototype)); m(Object.create(new L())); function F() {} m(new F()); F.prototype = {}; m(new F()); m(Object.create(F.prototype)); m(new (class {})()); var An = function () {}; m(new An()); m(new (function () {})()); m(K.prototype); m(Object.prototype); m(Array.prototype); m(Math); m(Symbol.prototype); m(Object('str')); m(Object(5)); m(Object(-0)); m(Object(true)); m(Object(Symbol('b'))); m((function () { return arguments; })(1)); m([1, 2]); m([]);",
    "var m = v => { try { Object.defineProperty({}, 'a', {get: v}); print('none'); } catch (e) { print(e.message); } }; var T = Symbol.toStringTag; m({[T]: 'Tag'}); m({[T]: 5}); m({get [T]() { print('ran'); return 'G'; }}); m({constructor: 5}); m({constructor: function Own() {}}); m({constructor: {name: 'obj'}}); m({get constructor() { print('ran'); }}); m({__proto__: {constructor: function Up() {}}}); m({__proto__: {constructor: function () {}}}); m({__proto__: null, constructor: function Nul() {}}); m({toString() { print('ran'); return 'ts'; }}); m({toString: null}); m({toString: Object.prototype.toString}); m({get toString() { print('ran'); }}); m({__proto__: {toString() { return 'x'; }}}); m({__proto__: null, toString: Object.prototype.toString}); m({__proto__: null, toString: Object.prototype.toString, constructor: function N2() {}}); m({__proto__: null, [T]: 'T'}); m({__proto__: null, get [T]() { print('ran'); }}); m({__proto__: []}); m({__proto__: {__proto__: null}}); m(Object.assign([1], {[T]: 'Lt'})); m(Object.assign([1], {[T]: 5})); m(Object.assign([1], {toString: Object.prototype.toString}));",
    "var m = v => { try { Object.defineProperty({}, 'a', {get: v}); print('none'); } catch (e) { print(e.message); } }; class K { constructor() { this.constructor = 1; } } m(new K()); class N { static name = 'Other'; } m(new N()); class S { static name() {} } m(new S()); function R() {} Object.defineProperty(R, 'name', {value: 'Renamed'}); m(new R()); delete R.name; m(new R()); var k = 'dyn'; var o = {[k]: function () {}, [k + 1]: class {}, st: function () {}, sc: class {}, get acc() { return 1; }}; m(new o.dyn()); m(new o.dyn1()); m(new o.st()); m(new o.sc()); m({constructor: Object.getOwnPropertyDescriptor(o, 'acc').get}); m({constructor: Object.keys}); m({constructor: Function.prototype}); m({constructor: Array}); let l; l = class {}; m(new l()); (function (d = class {}) { m(new d()); })();",
    // The same in other messages, of functions given with bind, and with the name taken from elsewhere.
    "class K {} function F() {} t(() => Object.create({}, {a: {get: new F()}})); t(() => Object.setPrototypeOf(Object.freeze(new K()), {})); t(() => Reflect.apply(new K(), null, [])); t(() => Object.fromEntries([1, new K()])); t(() => Object.assign(Object.freeze(new K()), {a: 1})); t(() => 'a'.repeat(Object.assign(new K(), {valueOf: () => -1}))); var m = v => t(() => Object.defineProperty({}, 'a', {get: {constructor: v}})); m(function () {}.bind()); m(K.bind()); m(K.bind().bind()); m(Object.keys.bind()); m(Object.assign(F, {displayName: 'D'})); m((() => class {})()); m({'a b': function () {}}['a b']); m({[Symbol('s')]: function () {}}[Object.getOwnPropertySymbols({})[0]]); var o = {}; o.late = function () {}; m(o.late); m([function () {}][0]);",
];

#[test]
fn a_message_names_a_constructor_as_chrome_does() {
    as_chrome("OBJECT_CLASS_NAMES", showing(OBJECT_CLASS_NAMES));
}

/// Why an assignment or a definition was refused.
const OBJECT_REFUSALS: &[&str] = &[
    // What Object.assign says when the target refuses.
    "var o = Object.freeze({a: 1, get g() { return 1; }}); t(() => Object.assign(o, {a: 1})); t(() => Object.assign(o, {b: 1})); t(() => Object.assign(o, {g: 1})); t(() => Object.assign(o, {[Symbol('s')]: 1})); t(() => Object.assign(o, {5: 1})); t(() => Object.assign(Object.create(o), {a: 1})); t(() => Object.assign(Object.create(o), {g: 1})); t(() => Object.assign(Object.freeze([1]), [2])); t(() => Object.assign(Object.freeze([1]), {1: 2})); t(() => Object.assign(Object.freeze([1]), {length: 0})); t(() => Object.assign(Object.freeze(Object.create(null)), {q: 1})); var s = Symbol('ro'); t(() => Object.assign(Object.defineProperty({}, s, {value: 1}), {[s]: 2})); t(() => Object.assign({get [s]() { return 1; }}, {[s]: 2})); t(() => Object.assign('ab', {0: 'x'})); t(() => Object.assign('ab', {length: 1})); t(() => Object.assign('ab', 'cd')); t(() => Object.assign(Object.preventExtensions(new Error('e')), {z: 1})); t(() => Object.assign(Object.defineProperty([1, 2], 'length', {writable: false}), {2: 3})); t(() => Object.assign(Object.defineProperty([1, 2, 3], 1, {configurable: false}), {length: 0}));",
    "var l = Object.defineProperty([1, 2, 3], 2, {configurable: false}); t(() => Object.defineProperty(l, 'length', {value: 0, writable: false})); t(() => l); print(w(l, 'length')); t(() => Object.defineProperty(l, 'length', {value: 0})); l = Object.defineProperty([1, 2, 3], 0, {configurable: false}); t(() => Object.defineProperty(l, 'length', {value: {valueOf() { print('valueOf'); return 0; }}})); t(() => l); t(() => Object.defineProperties([1], {length: {value: 0, enumerable: true}}));",
    "var f = v => t(() => Object.prototype.toLocaleString.call({toString: v})); f('str'); f(''); f(true); f(false); f(null); f(-0); f(Symbol('s')); f({}); f([]); f(1.5); f(NaN);",
    // Whether a message names the object that was asked or the one that has the property.
    "var N = (n, o) => Object.assign(Object.create(o || null), {toString: Error.prototype.toString, name: n}); var up = N('up'); Object.defineProperty(up, 'ro', {value: 1}); Object.defineProperty(up, 'g', {get() { return 1; }}); var down = N('down', up); t(() => Object.assign(down, {ro: 2})); t(() => Object.assign(down, {g: 2})); var x = N('x'); Object.preventExtensions(x); t(() => Object.setPrototypeOf(x, {__proto__: x})); t(() => Object.setPrototypeOf(x, x)); t(() => Object.setPrototypeOf(x, {}));",
    "var T = Symbol.toStringTag; var l = Object.defineProperty([1, 2, 3], 1, {configurable: false}); l[T] = 'Mine'; t(() => Object.defineProperty(l, 'length', {value: 0})); t(() => Object.assign(l, {length: 0})); l = Object.defineProperty([1, 2, 3], 1, {configurable: false}); Object.setPrototypeOf(l, null); t(() => { Object.defineProperty(l, 'length', {value: 0}); }); t(() => { Object.assign(l, {length: 0}); }); l = [1, 2, 3]; t(() => Object.defineProperty(l, 'length', {value: {valueOf() { Object.defineProperty(l, 'length', {writable: false}); return 0; }}})); l = [1, 2, 3]; t(() => Object.assign(l, {length: {valueOf() { Object.defineProperty(l, 'length', {writable: false}); return 0; }}}));",
    "var m = v => { try { Object.defineProperty({}, 'a', {get: v}); print('none'); } catch (e) { print(e.message); } }; var bare = v => m(Object.setPrototypeOf(v, null)); bare((function () { return arguments; })(1)); bare((function () { 'use strict'; return arguments; })(1)); bare([]); bare(Object('s')); bare(Object(1)); bare(Object(true)); bare(Object(Symbol())); bare(Object.create(Math)); bare(new Error('x'));",
    // A function as the target, and as what an object inherits from.
    "var f = Object.keys; t(() => Object.assign(f, {name: 'q'})); t(() => Object.assign(f, {length: 5})); t(() => Object.assign(Object.create(f), {name: 'q'})); t(() => Object.assign(Object.freeze(Object.values), {name: 1})); t(() => Object.assign(Object.values, {extra: 1})); t(() => Object.assign(Reflect.apply, {[Symbol.toStringTag]: 1})); var g = Object.defineProperty(Object.entries, 'half', {get: function () { return 1; }}); t(() => Object.assign(g, {half: 2})); t(() => Object.assign(Object.create(g), {half: 2})); Object.defineProperty(Object.is, Symbol('d'), {value: 1}); t(() => Object.assign(Object.is, {[Object.getOwnPropertySymbols(Object.is)[0]]: 2})); t(() => Object.assign(Array, {prototype: 1})); t(() => Object.assign(Function.prototype, {name: 1})); var h = Object.hasOwn; h[Symbol.replace] = 1; t(() => 'x'.replaceAll(h, '')); t(() => Object.setPrototypeOf(Object.freeze(Object.is), {})); t(() => Object.defineProperty(Object.values, 'more', {value: 1}));",
];

#[test]
fn a_refused_change_is_explained_as_chrome_does() {
    as_chrome("OBJECT_REFUSALS", showing(OBJECT_REFUSALS));
}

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

/// `Object.groupBy`.
const OBJECT_GROUP_BY: &[&str] = &[
    "t(() => Object.groupBy([1, 2, 3, 4, 5], x => x % 2 ? 'odd' : 'even')); t(() => Object.groupBy([], x => x)); var r = Object.groupBy(['a', 'b'], (v, i) => i); t(() => r); print(Object.getPrototypeOf(r), a(r, 0), a(r[0], 0), a(r[0], 'length'), Array.isArray(r[0])); t(() => Object.groupBy(['h', 'e', 'l', 'l', 'o'], x => x)); t(() => Object.groupBy([3, 1, 2], x => x)); t(() => Object.groupBy([1, 2], x => Symbol.iterator)); t(() => Object.groupBy([1, 2, 3], () => {})); t(() => Object.groupBy([1, , 3], x => typeof x)); t(() => Object.groupBy([1], x => '__proto__')); t(() => Object.groupBy([1, 2], x => ({toString() { return 'k' + x; }}))); t(() => Object.groupBy([-0, 0], x => x));",
    "Object.groupBy(['p', 'q'], function () { print(arguments.length, q(arguments[0]), arguments[1], this === globalThis); return 1; }); Object.groupBy(['p'], function () { 'use strict'; print(this); }); t(() => Object.groupBy()); t(() => Object.groupBy(null, x => x)); t(() => Object.groupBy(undefined, 5)); t(() => Object.groupBy([])); t(() => Object.groupBy([], 5)); t(() => Object.groupBy([], {})); t(() => Object.groupBy([], 'f')); t(() => Object.groupBy([], [])); t(() => Object.groupBy([], Symbol('f'))); t(() => Object.groupBy(5, 5)); t(() => Object.groupBy(5, x => x)); t(() => Object.groupBy({}, x => x)); t(() => Object.groupBy(true, x => x)); t(() => Object.groupBy({[Symbol.iterator]: 5}, x => x));",
    "var it = (v, ret) => { var n = 0; return {[Symbol.iterator]() { return {next() { return n++ < v.length ? {value: v[n - 1], done: false} : {done: true}; }, return: ret}; }}; }; var shut = () => { print('closed'); return {}; }; t(() => Object.groupBy(it([1, 2], shut), x => 'k')); t(() => Object.groupBy(it([1, 2], shut), x => { throw 'cb'; })); t(() => Object.groupBy(it([1], shut), x => ({toString() { throw 'text'; }}))); t(() => Object.groupBy(it([1], () => { throw 'closing'; }), x => { throw 'cb'; })); t(() => Object.groupBy({[Symbol.iterator]() { return {next() { throw 'next'; }, return: shut}; }}, x => x)); t(() => Object.groupBy({[Symbol.iterator]() { return {}; }}, x => x)); t(() => Object.groupBy({[Symbol.iterator]() { return 5; }}, x => x)); var l = [1, 2]; t(() => Object.groupBy(l, x => { if (l.length < 5) l.push(x + 10); return 'all'; }));",
    // A string gives its characters, a pair of halves as one, here and to the others.
    r#"t(() => Object.fromEntries('ab')); t(() => Object.fromEntries('')); t(() => Object.groupBy('hello', x => x)); t(() => Object.groupBy('a\ud83d\ude00\ud83db', x => x.length)); t(() => new AggregateError('ab').errors); t(() => Object.groupBy(Object('aa'), x => x));"#,
];

#[test]
fn object_group_by_answers_as_chrome_does() {
    as_chrome("OBJECT_GROUP_BY", showing(OBJECT_GROUP_BY));
}

/// What a message would have to say that the engine does not know: a function's source, or the name a function under a
/// number was made with. The error is thrown, and the program stops when it reads the message.
const OBJECT_STOPS: &[&str] = &[
    "try { Object.setPrototypeOf(Object.freeze(function f() {}), {}); } catch (e) { print(e.message); }",
    "try { Object.assign(Object.freeze(function f() {}), {name: 1}); } catch (e) { print(e.message); }",
    "try { Object.create({constructor: {5: function () {}}[5]}, {a: 1}); } catch (e) { print(typeof e.message); } try { Object.defineProperty({}, 'a', {get: {constructor: {5: function () {}}[5]}}); } catch (e) { print(e.message); }",
    "try { Object.defineProperty({}, 'a', {get: globalThis}); } catch (e) { print(e.message); }",
    // A built-in that is not there yet is no accessor in Chrome.
    "print(Date.prototype.__lookupGetter__('toLocaleDateString'));",
    "print(Object.create(Date.prototype).__lookupSetter__('toLocaleDateString'));",
    "Date.prototype.__defineGetter__('toLocaleDateString', function () { return 1; }); print(Date.prototype.toLocaleDateString);",
    "print(Object.assign({}, Object.defineProperty(Date.prototype, 'toLocaleDateString', {enumerable: true})).toLocaleDateString);",
];

#[test]
fn a_message_the_engine_cannot_write_stops_the_program() {
    must_stop(OBJECT_STOPS);
}
