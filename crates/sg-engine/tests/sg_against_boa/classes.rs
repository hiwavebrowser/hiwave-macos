//! Classes, subclasses and private names.
use super::*;

/// Classes without `extends`: declarations and expressions, the constructor, methods, accessors and static members,
/// computed keys, the two bindings of the name, fields, static fields and static blocks, and what a class is named.
/// Chrome for Testing 148.0.7778.216 answers all of these as the fork does.
const CLASSES: &[&str] = &[
    "class A { constructor(x) { this.x = x; } get() { return this.x; } } var a = new A(3); print(typeof A, a.x, a.get(), a instanceof A, a.constructor === A, A.prototype.constructor === A, Object.getPrototypeOf(a) === A.prototype, Object.getPrototypeOf(A) === Function.prototype, A.name, A.length);",
    "class A { m() {} } try { A(); } catch (e) { print(e.name); } try { A.call({}); } catch (e) { print(e.name); } try { A.apply(new A(), []); } catch (e) { print(e.name); } try { new A.prototype.m(); } catch (e) { print(e.name); } var B = A.bind(null); try { B(); } catch (e) { print(e.name); } print(new B() instanceof A);",
    "class A { constructor(a, b) {} m(x) {} static s(x, y, z) {} get g() { return 1; } set g(v) {} } var names = Object.getOwnPropertyNames; print(names(A).join(), '|', names(A.prototype).join(), '|', Object.keys(A).length, Object.keys(A.prototype).length, '|', names(new A()).length); for (var k in new A()) print('seen', k);",
    "class A { m() {} static s() {} get g() { return 1; } } var d = Object.getOwnPropertyDescriptor; var p = d(A, 'prototype'); var m = d(A.prototype, 'm'); var c = d(A.prototype, 'constructor'); var s = d(A, 's'); var g = d(A.prototype, 'g'); print([p.writable, p.enumerable, p.configurable].join(), [m.writable, m.enumerable, m.configurable].join(), [c.writable, c.enumerable, c.configurable].join(), [s.writable, s.enumerable, s.configurable].join(), [typeof g.get, g.set, g.enumerable, g.configurable].join());",
    "class A { m() {} get g() { return 1; } set g(v) {} static s() {} static get t() { return 2; } } var d = Object.getOwnPropertyDescriptor; var g = d(A.prototype, 'g'); print(A.prototype.m.name, g.get.name, g.set.name, A.s.name, d(A, 't').get.name, A.prototype.m.length, g.set.length, typeof A.prototype.m.prototype, typeof A.s.prototype, Object.getOwnPropertyNames(A.prototype.m).join());",
    "class A { static make(x) { return new this(x); } static who() { return this === A; } constructor(x) { this.x = x; } } print(A.make(7).x, A.who(), typeof A.make, 'make' in A.prototype, (0, A.who)());",
    "class A { constructor() { this.v = 1; } get twice() { return this.v * 2; } set twice(x) { this.v = x / 2; } static get kind() { return 'k'; } static set kind(x) { A.last = x; } } var a = new A(); a.twice = 10; A.kind = 'z'; print(a.v, a.twice, A.kind, A.last);",
    "var log = []; var key = function (k) { log.push(k); return k; }; class A { [key('a')]() { return 1; } static [key('b')]() { return 2; } get [key('c')]() { return 3; } [key('d') + 1]() { return 4; } } var a = new A(); print(log.join(), a.a(), A.b(), a.c, a.d1(), a.a.name, A.b.name, Object.getOwnPropertyDescriptor(A.prototype, 'c').get.name, a.d1.name);",
    "var A = class { m() { return 1; } }; var B = class Named { who() { return Named; } }; var b = new B(); print(A.name, B.name, typeof Named, b.who() === B, new A().m(), (class {}).name === '', (class X {}).name);",
    "var B = class Named { set() { Named = 1; } get() { return typeof Named; } }; var b = new B(); try { b.set(); } catch (e) { print(e.name); } print(b.get(), B.name);",
    "class A { set() { A = 5; } } try { new A().set(); } catch (e) { print(e.name); } print(typeof A); A = 7; print(A);",
    "try { new A(); } catch (e) { print(e.name); } class A {} print(typeof A); { try { B; } catch (e) { print(e.name); } class B {} print(typeof B); } print(typeof B);",
    "function f() { try { return typeof C; } catch (e) { return e.name; } class C {} } print(f()); function g() { class C { m() { return 1; } } return new C().m(); } print(g(), typeof C);",
    "class A { m() { return this; } static s() { return this; } } var m = new A().m; var s = A.s; print(m(), s(), (function () { return typeof this; })());",
    "class A { a = 1; b = this.a + 1; c; ['d' + 1] = 4; 'e f' = 5; 6 = 6; } var a = new A(); print(Object.getOwnPropertyNames(a).join(), a.a, a.b, a.c, a.d1, a['e f'], a[6], 'a' in A.prototype, Object.keys(a).length);",
    "class A { x = 1; constructor(y = this.x) { this.order = Object.getOwnPropertyNames(this).join(); this.y = y; this.x = 2; } } var a = new A(); print(a.order, a.x, a.y, Object.getOwnPropertyNames(a).join());",
    "var n = 0; class A { id = ++n; f = () => this.id; g = function () { return this; }; } var a = new A(); var b = new A(); var f = a.f; var g = a.g; print(a.id, b.id, f(), b.f(), g(), a.f.name, a.g.name, a.f === b.f);",
    "var log = []; class A { [(log.push('k1'), 'p')] = log.push('v1'); static [(log.push('k2'), 'q')] = log.push('s'); [(log.push('k3'), 'r')] = log.push('v3'); } print(log.join()); new A(); new A(); print(log.join(), A.q);",
    "class A { static a = 1; static b = this.a + 1; static c = A.b + 1; static f = () => this; static n; } print(A.a, A.b, A.c, A.f() === A, A.n, Object.getOwnPropertyNames(A).join(), Object.keys(A).join());",
    "class A { static count = 0; static { this.count = 5; A.viaName = typeof A; var local = 1; this.local = typeof local; } static after = this.count + 1; static { this.last = A.after; } } print(A.count, A.viaName, A.local, A.after, A.last, typeof local);",
    "class A { set x(v) { print('setter ran'); } } class B { x = 1; } Object.setPrototypeOf(B.prototype, A.prototype); var b = new B(); print(b.x, Object.getOwnPropertyDescriptor(b, 'x').enumerable, Object.getOwnPropertyDescriptor(b, 'x').writable);",
    "class A { constructor() { return { other: 1 }; } } class B { constructor() { return 5; } } class C { constructor() { this.t = new.target === C; } } print(new A().other, new A() instanceof A, new B() instanceof B, new C().t);",
    "class A { m() { return 1; } m() { return 2; } get v() { return 1; } v() { return 3; } static s() { return 1; } static get s() { return 4; } } var a = new A(); print(a.m(), typeof a.v, a.v(), A.s, Object.getOwnPropertyNames(A.prototype).join());",
    "class A { static name = 'own'; } class B { static name() { return 1; } } class C { static length = 9; } class D { static get name() { return 'got'; } } print(A.name, typeof B.name, C.length, D.name, Object.getOwnPropertyNames(A).join(), Object.getOwnPropertyNames(B).join(), Object.getOwnPropertyDescriptor(A, 'name').writable, Object.getOwnPropertyDescriptor(A, 'name').enumerable);",
    "var o = { C: class {}, D: class Inner {}, ['E' + 1]: class {}, F: class { static name = 'mine'; } }; var x; x = class {}; var y = [class {}][0]; print(o.C.name, o.D.name, o.E1.name, o.F.name, x.name, y.name === '', Object.getOwnPropertyNames(y).join());",
    "class A { f = function () {}; a = () => 1; c = class {}; n = function named() {}; ['k' + 1] = function () {}; static s = function () {}; static ['t' + 1] = () => 1; } var a = new A(); print(a.f.name, a.a.name, a.c.name, a.n.name, a.k1.name, A.s.name, A.t1.name);",
    "var made = []; for (var i = 0; i < 3; i++) { made.push(class { static id = i; get() { return i; } }); } print(made[0].id, made[2].id, new made[1]().get(), made[0] === made[1], made[0].prototype === made[1].prototype);",
    "class A { constructor() { this.args = arguments.length; } m() { return arguments[1]; } static s(a, b = a + 1) { return [a, b, arguments.length].join(); } } print(new A(1, 2, 3).args, new A().m(1, 2), A.s(1), A.s(1, 5));",
    "class Counter { count = 0; inc() { this.count++; return this; } static from(n) { var c = new Counter(); c.count = n; return c; } get next() { return this.count + 1; } } var c = Counter.from(5).inc().inc(); print(c.count, c.next, new Counter().inc().count, c instanceof Counter);",
    "class A { 'quoted name'() { return 1; } 42() { return 2; } 1.5() { return 3; } static 'x y'() { return 4; } get 7() { return 5; } } var a = new A(); print(a['quoted name'](), a[42](), a[1.5](), A['x y'](), a[7], a[42].name, Object.getOwnPropertyNames(A.prototype).join());",
    "class A { static make() { return class B { tag() { return [typeof A, typeof B].join(); } }; } } var B = A.make(); print(new B().tag(), B.name, A.make() === B, typeof B.prototype.tag);",
    "class A { constructor() { this.self = () => this; this.t = () => new.target; } } var a = new A(); print(a.self() === a, a.t() === A);",
    "class A { m() { 'use strict'; x_undeclared = 1; } n() { return delete Object.prototype; } } try { new A().m(); } catch (e) { print(e.name); } try { print(new A().n()); } catch (e) { print(e.name); }",
    "class A { static ['proto' + 'type']() {} } print('not reached');",
    "class A { static ['proto' + 'type'] = 1; } print('not reached');",
    "class A { x = 1; static f(o) { return new A(); } } A.prototype.y = 2; var a = new A(); print(a.hasOwnProperty('x'), a.hasOwnProperty('y'), a.y, Object.prototype.toString.call(a), Object.prototype.toString.call(A), '' + (Object.getPrototypeOf(A.prototype) === Object.prototype));",
    "var C = class { static me = this; inner = class { static owner = 1; }; }; print(C.me === C, new C().inner.name, new C().inner === new C().inner);",
    "class A { x = this.y; y = 1; z = (() => this.y)(); } var a = new A(); print(a.x, a.y, a.z, Object.getOwnPropertyNames(a).join());",
    "class A { static x = 1; static { try { undefinedName; } catch (e) { this.caught = e.name; } } static y = (function () { return typeof this; })(); } print(A.x, A.caught, A.y);",
    "class A { constructor() { this.a = 1; } } var a1 = new A(); A.prototype.late = function () { return this.a; }; A.prototype.constructor = null; var a2 = new A(); print(a1.late(), a2.late(), a2.constructor, Object.getPrototypeOf(a2) === A.prototype); A.prototype = {}; print(Object.getPrototypeOf(new A()) === Object.getPrototypeOf(a1));",
    "switch (1) { case 0: class A {} case 1: try { print(typeof A); } catch (e) { print(e.name); } } var f = function () { return class {}; }; print(f().name === '', f() === f());",
    "class A { ['constructor']() { return 'method'; } } var a = new A(); print(typeof A.prototype.constructor, a.constructor(), A.prototype.constructor === A, Object.getOwnPropertyNames(A.prototype).join());",
    "var t = typeof class {}; var u = new (class { v = 8; })().v; var w = (class { static s = 3; }).s; print(t, u, w, new class { constructor(x) { this.x = x; } }(4).x);",
    // Nesting, closures, errors while a class is made, and members that share a name.
    "class Outer { inner = new (class Inner { v = 2; get twice() { return this.v * 2; } })(); static make() { return new Outer().inner.twice; } } print(Outer.make(), new Outer().inner.constructor.name);",
    "var fs = []; for (let i = 0; i < 3; i++) { class K { get() { return i; } static tag = 't' + i; } fs.push(K); } print(fs[0].tag, fs[2].tag, new fs[1]().get(), new fs[2]().get(), fs[0].name);",
    "class Node { constructor(v, next) { this.v = v; this.next = next; } static list(n) { return n === 0 ? null : new Node(n, Node.list(n - 1)); } sum() { return this.v + (this.next ? this.next.sum() : 0); } } print(Node.list(10).sum(), Node.list(3).next.next.v);",
    "var x = class x { static y = x; static z = typeof x; m() { return x; } }; var keep = x; x = 1; print(keep.y === keep, keep.z, new keep().m() === keep, x);",
    "var leak; var r; try { r = class A { static { leak = function () { return A; }; throw new RangeError('stop'); } }; } catch (e) { print(e.name); } print(typeof leak(), leak().name, typeof r);",
    "function F() { this.t = new.target === F; class A { x = new.target; static y = new.target; static { A.z = new.target; } m() { return new.target; } constructor() { this.own = new.target === A; } } var a = new A(); this.r = [a.x, A.y, A.z, a.m(), a.own].join(); } print(new F().t, new F().r);",
    "function f() { class A { [typeof this]() { return 1; } static t = typeof this; u = typeof this; } return Object.getOwnPropertyNames(A.prototype).join() + ' ' + A.t + ' ' + new A().u; } print(f(), f.call(5), f.call('s'));",
    "class A { m() { return 'proto'; } m = 'own'; static s() { return 1; } } var a = new A(); print(a.m, A.prototype.m(), a.hasOwnProperty('m'), delete a.m, a.m());",
    "class A { x = 1; constructor(a, b = a) { this.args = arguments.length; this.t = new.target === A; this.sum = a + b + this.x; } } var a = new A(5); print(a.args, a.t, a.sum, new A(1, 2, 3).args, Object.getOwnPropertyNames(a).join());",
    "function f(a = class { m() { return typeof a; } }) { return new a().m(); } print(f(), f(class { m() { return 'given'; } }));",
    "class A { static { var v = 1; let l = 2; function inner() { return v + l; } class B { static w = inner(); } A.r = B.w; A.arrow = () => this === A; } } print(A.r, A.arrow(), typeof v, typeof inner, typeof B);",
    "class A { a = 1; b = (function () { throw new RangeError('stop'); })(); c = 3; } try { new A(); } catch (e) { print(e.name); } class B { a = 1; constructor() { print(Object.getOwnPropertyNames(this).join()); throw new SyntaxError('ctor'); } } try { new B(); } catch (e) { print(e.name); }",
    "var log = []; var k = function (n) { log.push(n); return n; }; class A { static [k('s1')]() {} [k('f1')] = 1; static [k('sf')] = log.push('init'); [k('m')]() {} static { log.push('block'); } static [k('s2')] = 2; } print(log.join());",
    "'use strict'; class A {} try { A.prototype = {}; } catch (e) { print(e.name); } try { delete A.prototype; } catch (e) { print(e.name); } A.prototype.x = 1; print(new A().x, delete A.name, A.name === '', Object.getOwnPropertyNames(A).join());",
    "class A { static prototype() {} }",
    "class A { constructor() {} constructor() {} }",
    "class A { x = arguments; }",
    "class A { constructor = 1; }",
    "class A { get constructor() { return 1; } }",
    "class A { static { return 1; } }",
    "class A { 1 = 'one'; b = 'b'; 0 = 'zero'; a = 'a'; ['1'] = 'again'; } var a = new A(); print(Object.getOwnPropertyNames(a).join(), a[1], a[0]);",
    "class A { static x = 1; static x = 2; y = 1; y = 2; static get z() { return 1; } static z = 3; } print(A.x, new A().y, A.z, Object.getOwnPropertyDescriptor(A, 'z').writable);",
    "var o = { m() { return class { v = this; static s = this; }; } }; var C = o.m(); var c = new C(); print(c.v === c, C.s === C, typeof o.m);",
    "class A { get x() { return 1; } static get x() { return 2; } static set x(v) { A.set = v; } } var a = new A(); a.x = 5; A.x = 6; print(a.x, A.x, A.set);",
    "class A { f = () => this; static make() { return new this().f; } } var f = A.make(); print(f() instanceof A, f().f === f, typeof f.prototype, f.name);",
    "class A { x = 1; } class B { constructor() { return new A(); } y = 2; } var b = new B(); print(b.x, b.y, b instanceof A, b instanceof B);",
    "class Stack { items = []; push(v) { this.items.push(v); return this; } pop() { return this.items.pop(); } get size() { return this.items.length; } static of() { var s = new Stack(); for (var i = 0; i < arguments.length; i++) s.push(arguments[i]); return s; } } var s = Stack.of(1, 2, 3); print(s.size, s.pop(), s.size, new Stack().items === new Stack().items);",
    "function outer() { var count = 0; return class { inc() { return ++count; } static reset() { count = 0; } }; } var C1 = outer(); var C2 = outer(); new C1().inc(); new C1().inc(); print(new C1().inc(), new C2().inc(), (C1.reset(), new C1().inc()));",
    "'use strict'; var o = Object.freeze({}); try { class A { [(o.x = 1, 'k')]() {} } } catch (e) { print(e.name); } var n = 0; class B { [(n += 1, 'a' + n)]() { return n; } static [(n *= 10, 'b' + n)] = n; [n++] = n; } print(Object.getOwnPropertyNames(B.prototype).join(), B.b10, new B()[10], new B()[10], n);",
    "function f() { var o = Object.freeze({}); class A { m() { o.x = 1; } static s() { return delete o.nothing; } } try { new A().m(); } catch (e) { print(e.name); } print(A.s()); o.x = 2; print(o.x); } f();",
    // A constructor is strict code, and a function inside a member has its own `this`. (Deliberate breakages.)
    "class A { constructor() { try { undeclaredName = 1; } catch (e) { this.e = e.name; } this.t = (function () { return this; })(); } } var a = new A(); print(a.e, typeof undeclaredName, a.t);",
    "class A { x = (function () { return this; })(); y = (function () { return typeof this; }).call('s'); m() { return (function () { return this; })(); } static s = (function () { return this; })(); } var a = new A(); print(a.x, a.y, a.m(), A.s);",
];

#[test]
fn classes_answer_as_chrome_does() {
    as_chrome("CLASSES", CLASSES.iter().map(|p| (*p).to_owned()).collect());
}

/// Where the fork is wrong about a class, with the answers of Chrome for Testing 148.0.7778.216: a field that reads
/// a static field of its class (the fork prints nothing at all), a class's name used in its own computed key, a
/// binding whose class was never finished, and an anonymous class named after a computed key, whose static members
/// can read the name or replace it.
const CLASSES_AS_CHROME: &[(&str, &str)] = &[
    (
        "var seen = 0; class A { a = A.count++; b = seen++; static count = 10; who = () => A.name + this.a; } var x = new A(); var y = new A(); print(x.a, y.a, x.b, y.b, A.count, x.who(), y.who());",
        "10 11 0 1 12 A10 A11\n# ok\n",
    ),
    (
        "try { class A { [A.x]() {} } } catch (e) { print(e.name); } try { var B = class C { static [C]() {} }; } catch (e) { print(e.name); } try { class D { static x = D.y.z; } } catch (e) { print(e.name); }",
        "ReferenceError\nReferenceError\nTypeError\n# ok\n",
    ),
    (
        "var C = class { static name = (() => 'computed')(); }; var D = class { static n = this.name; }; var E = { k: class { static n = this.name; } }.k; var F = { ['x' + 1]: class { static n = this.name; } }.x1; print(C.name, D.n, E.n, F.n, F.name);",
        "computed D k x1 x1\n# ok\n",
    ),
    (
        "class A { ['a' + 'b'] = function () {}; ['c' + 'd'] = class {}; ['e' + 'f'] = class { static name = 'own'; }; static ['g' + 'h'] = class { static name = 'own'; }; static ['i' + 'j'] = () => 1; } var a = new A(); print(a.ab.name, a.cd.name, a.ef.name, A.gh.name, A.ij.name);",
        "ab cd own own ij\n# ok\n",
    ),
    (
        "'use strict'; var leak; try { class A { static [(leak = function () { return A; }, 'k')] = 1; static [(function () { throw new RangeError('stop'); })()] = 2; } } catch (e) { print(e.name); } try { leak(); } catch (e) { print(e.name); }",
        "RangeError\nReferenceError\n# ok\n",
    ),
];

#[test]
fn classes_answer_as_chrome_does_where_the_fork_is_wrong() {
    for (source, expected) in CLASSES_AS_CHROME {
        let got = on_script_thread(move || SgEngine::new().try_run(source).map(|o| o.render()));
        assert_eq!(got.as_deref(), Ok(*expected), "{source}");
    }
}

/// Classes that extend: `super(...)` and what `this` is before and after it, the constructor a class gets when it
/// writes none, what a constructor may return, `super.name` read, called and assigned, static members inherited,
/// fields, `extends null`, a parent that cannot be one, parents that are plain functions and built-in constructors,
/// and a parent replaced after the class was made. Chrome for Testing 148.0.7778.216 answers all of these as the
/// fork does.
const SUBCLASSES: &[&str] = &[
    "class A { constructor(x) { this.x = x; } who() { return 'A'; } } class B extends A { constructor(x, y) { super(x); this.y = y; } who() { return 'B<' + super.who() + '>'; } } var b = new B(1, 2); print(b.x, b.y, b.who(), b instanceof B, b instanceof A, Object.getPrototypeOf(B) === A, Object.getPrototypeOf(B.prototype) === A.prototype, b.constructor === B, B.name, B.length);",
    "class A { constructor() { this.args = arguments.length; this.target = new.target.name; this.last = arguments[arguments.length - 1]; } } class B extends A {} class C extends B {} var c = new C(1, 2, 3); print(c.args, c.target, c.last, new B().args, new B().last, B.length, C.name, Object.getOwnPropertyNames(c).join());",
    "class A {} class B extends A { constructor() { try { this.x = 1; } catch (e) { print(e.name); } super(); this.x = 2; } } print(new B().x); class C extends A { constructor() {} } try { new C(); } catch (e) { print(e.name); } class D extends A { constructor() { super(); try { super(); } catch (e) { print(e.name); } } } print(new D() instanceof D);",
    "var made = 0; class A { constructor() { made++; } } class B extends A { constructor() { super(); try { super(); } catch (e) { this.second = e.name; } } } var b = new B(); print(made, b.second);",
    "class A { static s() { return 'A.s'; } static who() { return this.name; } } class B extends A { static s() { return 'B.s>' + super.s(); } static t() { return super.who(); } } print(B.s(), B.who(), B.t(), B.hasOwnProperty('who'), Object.getOwnPropertyNames(B).join());",
    "class A { get v() { return this.base * 2; } set v(x) { this.base = x; } m() { return 'm'; } } class B extends A { constructor() { super(); this.base = 5; } get v() { return super.v + 1; } set v(x) { super.v = x * 10; } k(name) { return super[name](); } } var b = new B(); var first = b.v; b.v = 3; print(first, b.base, b.v, b.k('m'));",
    "class A { m() { return 'A.m'; } } class B extends A { m() { var f = () => super.m(); return f(); } n() { return [1].map(() => super.m() + this.tag).join(); } } var b = new B(); b.tag = '!'; print(b.m(), b.n());",
    "class N extends null {} print(Object.getPrototypeOf(N.prototype), Object.getPrototypeOf(N) === Function.prototype, typeof N); try { new N(); } catch (e) { print(e.name); } class M extends null { constructor() { return Object.create(M.prototype); } static s() { return typeof super.call; } m() { return 1; } } print(new M().m(), M.s(), new M() instanceof M);",
    "try { class A extends 5 {} } catch (e) { print(e.name); } try { class B extends (() => 1) {} } catch (e) { print(e.name); } try { class C extends {} {} } catch (e) { print(e.name); } function F() {} F.prototype = 5; try { class D extends F {} } catch (e) { print(e.name); } F.prototype = null; class E extends F {} print(Object.getPrototypeOf(E.prototype), Object.getPrototypeOf(E) === F); try { class G extends undefined {} } catch (e) { print(e.name); } var Bd = F.bind(); try { class H extends Bd {} } catch (e) { print(e.name); }",
    "var log = []; class A {} class B extends (log.push('h'), A) { [(log.push('k'), 'm')]() {} } print(log.join()); try { class C extends C {} } catch (e) { print(e.name); } try { var D = class E extends E {}; } catch (e) { print(e.name); }",
    "function F(a) { this.a = a; } F.prototype.m = function () { return this.a + 1; }; F.s = function () { return 's'; }; class G extends F { constructor(a) { super(a * 2); } m() { return super.m() * 10; } } var g = new G(2); print(g.a, g.m(), G.s(), g instanceof F, F.prototype.isPrototypeOf(g));",
    "class MyErr extends Error { constructor(m) { super(m); this.name = 'MyErr'; } } var e = new MyErr('bad'); print(e instanceof Error, e instanceof MyErr, e.message, '' + e, Object.prototype.toString.call(e), e.hasOwnProperty('message'), Object.getPrototypeOf(e) === MyErr.prototype); try { throw e; } catch (x) { print(x.name, x === e); } class T extends TypeError {} print(new T('t') instanceof TypeError, new T('t').name, '' + new T('t'));",
    "class L extends Array { sum() { var t = 0; for (var i = 0; i < this.length; i++) t += this[i]; return t; } } var l = new L(); l.push(1, 2, 3); print(l.length, l.sum(), Array.isArray(l), l instanceof L, l instanceof Array, new L(3).length, new L(1, 2).sum(), l.join('-')); l.length = 1; print(l.sum(), l[1]);",
    "class O extends Object { constructor() { super(); this.v = 1; } } var o = new O(); print(Object.getPrototypeOf(o) === O.prototype, o.v, o instanceof Object, o.hasOwnProperty('v'), typeof O.keys);",
    "class A { constructor() { this.a = 1; } } class B extends A { constructor() { var init = () => super(); var self = () => this; try { self(); } catch (e) { print(e.name); } init(); this.same = self() === this; var again = () => { try { super(); } catch (e) { return e.name; } }; this.again = again(); } } var b = new B(); print(b.a, b.same, b.again);",
    "class A {} class B extends A { constructor() { try { return; } finally { super(); } } } class C extends A { constructor() { try { super(); throw new RangeError('x'); } catch (e) { this.caught = e.name; } finally { this.fin = true; } } } var c = new C(); print(new B() instanceof B, c.caught, c.fin);",
    "class A { m() { return 'A'; } } class B extends A { m() { return 'B' + super.m(); } } class C extends B { m() { return 'C' + super.m(); } } var c = new C(); print(c.m()); class X { m() { return 'X'; } } Object.setPrototypeOf(B.prototype, X.prototype); print(c.m(), c instanceof A, c instanceof X); function Other() { this.other = true; } Object.setPrototypeOf(C, Other); print(new C().other, new C() instanceof C);",
    "class Shape { constructor() { if (new.target === Shape) throw new TypeError('abstract'); this.kind = new.target.name; } area() { return 0; } describe() { return this.kind + ':' + this.area(); } } class Sq extends Shape { constructor(s) { super(); this.s = s; } area() { return this.s * this.s; } } try { new Shape(); } catch (e) { print(e.name); } print(new Sq(3).describe());",
    "class A {} class B extends A { m() {} static s() {} } try { B(); } catch (e) { print(e.name); } print(Object.getOwnPropertyNames(B).join(), Object.getOwnPropertyNames(B.prototype).join(), typeof B.prototype.constructor, B.prototype.constructor === B, Object.getOwnPropertyDescriptor(B, 'prototype').writable);",
    "class A { constructor(v) { this.v = v; } } class B extends A { constructor(a = this) { super(1); } } try { new B(); } catch (e) { print(e.name); } class C extends A { constructor() { super(this.x); } } try { new C(); } catch (e) { print(e.name); } class D extends A { constructor() { super((() => typeof this)); } } try { new D().v(); print('ran'); } catch (e) { print(e.name); }",
    "var shared = { own: 0 }; class A { constructor() { return shared; } } class B extends A { f = 1; g = this === shared; } var b = new B(); print(b === shared, shared.f, shared.g, b instanceof B, Object.keys(shared).join());",
    "class A { set x(v) { print('setter'); } } class B extends A { x = 1; } var b = new B(); print(b.x, Object.getOwnPropertyNames(b).join());",
    "class N extends null { m() { try { return super.x; } catch (e) { return e.name; } } static make() { return Object.create(N.prototype); } } print(N.make().m());",
    "class A { static x = 1; static y = this.x + 1; static f() { return this.x; } } class B extends A { static z = super.y + this.x; static { B.w = super.f(); } } print(B.x, B.y, B.z, B.w, B.hasOwnProperty('x'), Object.keys(B).join()); B.x = 5; print(A.x, B.x, B.f(), A.f());",
    "class A { constructor() { this.log = ['A']; } } class B extends A { constructor() { super(); this.log.push('B'); } } class C extends B { c1 = this.log.push('field'); constructor() { super(); this.log.push('C'); } } print(new C().log.join());",
    "class A { get x() { return 'getter:' + this.tag; } } class B extends A { constructor() { super(); this.tag = 't'; } read() { return super.x; } write(v) { super.y = v; return this.hasOwnProperty('y') + ':' + this.y + ':' + A.prototype.hasOwnProperty('y'); } } var b = new B(); print(b.read(), b.write(7));",
    "var Base = class { hi() { return 'hi'; } }; var mix = function (S) { return class extends S { mixed() { return this.hi() + '+mix'; } }; }; class Final extends mix(mix(Base)) {} var f = new Final(); print(f.mixed(), Final.name, Object.getPrototypeOf(Final).name === '', f instanceof Base);",
    "class A { toString() { return 'A!'; } } class B extends A { toString() { return 'B(' + super.toString() + ')'; } valueOf() { return 42; } } var b = new B(); print('' + b, b + 1, [b].join());",
    "class A { constructor() { this.t = typeof this.m; } m() {} } class B extends A { m() {} constructor() { var r = super(); this.same = r === this; } } var b = new B(); print(b.t, b.same);",
    // `super(...)` from an arrow function that outlives the constructor, classes inside constructors, long chains.
    "var f; class A { constructor() { this.a = 1; } } class B extends A { constructor() { f = () => super(); throw new RangeError('early'); } } try { new B(); } catch (e) { print(e.name); } var made = f(); print(made.a, made instanceof B); try { f(); } catch (e) { print(e.name); }",
    "class A { constructor(x) { this.x = x; } } class B extends A { constructor(a, b = a * 2) { var n = arguments.length; var get = () => a + b; super(get()); this.n = n; this.t = new.target === B; this.get = get; a = 100; } } var b = new B(1); print(b.x, b.n, b.t, b.get());",
    "class Base2 { constructor() { this.kind = 'inner-base'; } } class A { constructor() { this.kind = 'outer-base'; } } class B extends A { constructor() { class Inner extends Base2 { constructor() { super(); this.i = 1; } } var x = new Inner(); super(); this.x = x; } } var b = new B(); print(b.kind, b.x.kind, b.x.i, b.x instanceof Base2, b instanceof A);",
    "class Outer { x = 1; make() { return class Inner extends Object { constructor() { super(); } }; } both() { return class extends Outer {}; } } var I = new Outer().make(); var J = new Outer().both(); print(Object.getOwnPropertyNames(new I()).join() === '', Object.getOwnPropertyNames(new J()).join());",
    "class A { m() { return typeof this; } } class B extends A { m() { return super.m(); } static s() { return super.toString === Function.prototype.toString; } } print(B.prototype.m.call(5), B.prototype.m.call('s'), B.prototype.m.call(undefined), B.s(), B.s.call(null));",
    "class A {} Object.defineProperty(A.prototype, 'ro', { value: 1, writable: false }); class B extends A { set() { super.ro = 2; } own() { super.fresh = 3; return Object.getOwnPropertyNames(this).join(); } } var b = new B(); try { b.set(); } catch (e) { print(e.name); } print(b.own(), b.fresh, A.prototype.fresh);",
    "var n = 0; class A { constructor(v) { if (v === 'bad') throw new RangeError('bad'); this.v = v; n++; } } class B extends A { constructor() { try { super('bad'); } catch (e) { this_is = e.name; } super('good'); } } var this_is; var b = new B(); print(this_is, b.v, n);",
    "class A { constructor() { this.a = 1; } } class B extends A { constructor() { return (() => { super(); this.b = 2; return this; })(); } } class C extends A { constructor(flag) { if (flag) super(); else { super(); this.other = true; } } } var b = new B(); print(b.a, b.b, b instanceof B, new C(true).other, new C(false).other);",
    "class A { constructor() { this.t = new.target.name; this.n = arguments.length; } } class B extends A {} class C extends B { constructor(a, b, c) { super(a, b, c, 4, 5); } } class D extends C {} var d = new D(1, 2, 3, 9, 9, 9, 9); print(d.t, d.n, new B(1, 2, 3, 4, 5, 6, 7, 8, 9, 10).n);",
    "class MyBool extends Boolean { flip() { return !this.valueOf(); } } var t = new MyBool(true); print(t.valueOf(), t.flip(), t instanceof Boolean, Object.prototype.toString.call(t), typeof t); class E1 extends Error { constructor(m) { super(m); this.name = 'E1'; } } class E2 extends E1 { constructor() { super('deep'); this.code = 7; } } var e = new E2(); print('' + e, e.code, e instanceof E1, e instanceof Error, e.hasOwnProperty('code'), e.hasOwnProperty('message'));",
    "class A {} class B extends A { constructor() { var t = 'unset'; try { t = this; } catch (e) { print(e.name); } var u = typeof t; super(); this.u = u; } } print(new B().u);",
    "class A { static create() { return new this(); } static who() { return this.name; } } class B extends A { extra = 1; } var b = B.create(); print(b instanceof B, b.extra, B.who(), A.create() instanceof B, Object.getPrototypeOf(B.create) === Function.prototype);",
    "class A { constructor() { this.c = this.constructor.name; } } class B extends A { constructor() { try { super.constructor; } catch (e) { print(e.name); } super(); this.sc = super.constructor === A; super.x = 1; this.own = this.hasOwnProperty('x'); } } var b = new B(); print(b.c, b.sc, b.own);",
    "var C = class { m() { return 0; } }; for (var i = 0; i < 60; i++) { C = class extends C { m() { return 1 + super.m(); } }; } var c = new C(); print(c.m(), c instanceof C); var D = class { constructor(n) { this.n = n; } }; for (var j = 0; j < 60; j++) { D = class extends D {}; } print(new D(7).n);",
    "var total = 0; class P { x = 1; constructor(k) { this.k = k; } } class Q extends P { y = this.x + this.k; constructor(k) { super(k); this.z = this.y * 2; } sum() { return this.x + this.y + this.z; } } for (var i = 0; i < 500; i++) { total += new Q(i).sum(); } print(total);",
    "class A { m() { return 'A'; } } class B extends A { m() { return { inner: () => super.m(), deep() { return 'own'; } }; } } var r = new B().m(); print(r.inner(), r.deep());",
    "function Legacy() { if (!(this instanceof Legacy)) return 'called'; this.l = 1; } Legacy.prototype.hello = function () { return 'hello'; }; class Modern extends Legacy { hello() { return super.hello() + '!'; } } var m = new Modern(); print(m.l, m.hello(), m instanceof Legacy, Legacy());",
    "class A { constructor() { return Object.create(null); } } class B extends A { v = 1; m() {} } var b = new B(); print(Object.getPrototypeOf(b), b.v, typeof b.m);",
    "class A { static x = 'ax'; static sm() { return 'A.sm'; } } class B extends A { static sm() { var f = () => super.sm() + '/' + super.x; return f(); } } class C extends B {} print(C.sm(), Object.getPrototypeOf(C) === B, C.x);",
    "'use strict'; class A {} class B extends A { constructor() { super(); } } var r = []; try { B(); } catch (e) { r.push(e.name); } try { B.call(new B()); } catch (e) { r.push(e.name); } r.push(typeof new B()); r.push(new B() instanceof A); print(r.join());",
    "class A { constructor() { this.v = 1; } } class B extends A { constructor() { var a = super(); var b = this; this.same = a === b; } } class C extends B { constructor() { var before = () => this; super(); this.ok = before() === this; } } var c = new C(); print(c.same, c.ok, c.v);",
    "class A { foo() { return 'foo'; } } class B extends A { ['comp' + 1]() { return super.foo(); } static ['s' + 1]() { return typeof super.foo; } get [(() => 'g')()]() { return super.foo() + '-g'; } } var b = new B(); print(b.comp1(), B.s1(), b.g);",
    // What a constructor returns is judged after its own `try` has ended.
    "var log = []; class C extends class {} { constructor() { try { return; } catch (e) { log.push('caught ' + e.name); super(); } finally { log.push('finally'); } } } try { new C(); print('made'); } catch (e) { print(e.name); } print(log.join());",
    "var log = []; class C extends class {} { constructor() { super(); try { return 'text'; } catch (e) { log.push('caught'); } finally { log.push('finally'); } } } try { new C(); } catch (e) { print(e.name); } print(log.join()); class D extends C { constructor() { try { super(); } catch (e) { log.push('outer ' + e.name); return {}; } } } print(typeof new D(), log.join());",
    // A parent must be a constructor even when it has a `prototype`; a function inside a constructor has its own `this`.
    "try { class A extends (() => 1) {} print('made'); } catch (e) { print(e.name); } try { class B extends ({ m() {} }).m {} print('made'); } catch (e) { print(e.name); } try { class C extends Math.max {} print('made'); } catch (e) { print(e.name); }",
    "var f = () => 1; f.prototype = {}; try { class A extends f {} print('made'); } catch (e) { print(e.name); } var m = { m() {} }.m; m.prototype = null; try { class B extends m {} print('made'); } catch (e) { print(e.name); }",
    "class P {} class C extends P { constructor() { super(); this.v = (function () { return this; }).call(7); var o = { m() { return this; } }; this.w = o.m() === o; this.u = (function () { return this; })(); } } var c = new C(); print(c.v, c.w, c.u);",
];

#[test]
fn subclasses_answer_as_chrome_does() {
    as_chrome("SUBCLASSES", SUBCLASSES.iter().map(|p| (*p).to_owned()).collect());
}

/// Where the fork is wrong about a subclass, with the answers of Chrome for Testing 148.0.7778.216: a constructor
/// that returns a primitive (the fork lets it), `super.name` in a field's value (the fork reads `undefined`), and a
/// class whose parent was replaced by `null`.
const SUBCLASSES_AS_CHROME: &[(&str, &str)] = &[
    (
        "class A {} var o = { other: 1 }; class B extends A { constructor() { super(); return o; } } class C extends A { constructor() { super(); return undefined; } } class D extends A { constructor() { super(); return 5; } } class E extends A { constructor() { return o; } } print(new B() === o, new C() instanceof C, new E() === o); try { new D(); } catch (e) { print(e.name); }",
        "true true true\nTypeError\n# ok\n",
    ),
    (
        "class A { x = 1; constructor() { this.seen = Object.getOwnPropertyNames(this).join(); } } class B extends A { y = this.x + 1; z = super.m; constructor() { super(); this.after = Object.getOwnPropertyNames(this).join(); } } A.prototype.m = 'pm'; var b = new B(); print(b.seen, b.after, b.y, b.z);",
        "x x,seen,y,z 2 pm\n# ok\n",
    ),
    (
        "class A {} class B extends A {} Object.setPrototypeOf(B, {}); try { new B(); } catch (e) { print(e.name); } Object.setPrototypeOf(B, null); try { new B(); } catch (e) { print(e.name); }",
        "TypeError\nTypeError\n# ok\n",
    ),
    (
        "class A { get v() { return 'A:' + this.tag; } static get sv() { return 'static:' + this.name; } } class B extends A { tag = 'b'; f = () => super.v; g = super.v; static get sv() { return super.sv + '!'; } static h = super.sv; } var b = new B(); print(b.f(), b.g, B.sv, B.h);",
        "A:b A:b static:B! static:B\n# ok\n",
    ),
    // A primitive returned inside `try`: the TypeError is not the constructor's to catch. (The fork prints nothing.)
    (
        "class C extends class {} { constructor() { super(); try { return 0; } catch (e) { return; } } } try { new C(); print('made'); } catch (e) { print(e.name); }",
        "TypeError\n# ok\n",
    ),
    (
        "class C extends class {} { constructor() { try { return 0; } catch (e) { super(); } } } try { new C(); print('made'); } catch (e) { print(e.name); }",
        "TypeError\n# ok\n",
    ),
    (
        "class C extends class {} { constructor() { var f = () => super(); try { return 0; } catch (e) { f(); } } } try { new C(); print('made'); } catch (e) { print(e.name); }",
        "TypeError\n# ok\n",
    ),
];

#[test]
fn subclasses_answer_as_chrome_does_where_the_fork_is_wrong() {
    for (source, expected) in SUBCLASSES_AS_CHROME {
        let got = on_script_thread(move || SgEngine::new().try_run(source).map(|o| o.render()));
        assert_eq!(got.as_deref(), Ok(*expected), "{source}");
    }
}

/// A static field cannot be defined on a class that a static block froze. The fork defines nothing and goes on;
/// Chrome for Testing 148.0.7778.216 throws.
#[test]
fn a_static_field_on_a_frozen_class_throws() {
    let got = on_script_thread(|| {
        let source = "class A { static { Object.freeze(this); } static x = 1; } print('not reached');";
        SgEngine::new().try_run(source).map(|o| o.render())
    });
    assert_eq!(got.as_deref(), Ok("# throw TypeError\n"));
}

/// Private names: fields, methods and accessors, on an object and on the class, `#x in o`, a name that is new
/// each time its class is made, and what a program can and cannot see of them.
const PRIVATE_NAMES: &[&str] = &[
    "class A { #x = 1; #y; get() { return this.#x; } set(v) { this.#x = v; return this; } y() { return this.#y; } } var a = new A(); print(a.get(), a.y(), a.set(5).get(), Object.keys(a).length, Object.getOwnPropertyNames(a).length, a.hasOwnProperty('#x'), '#x' in a, a['#x']);",
    "class A { #m() { return this === a ? 'self' : 'other'; } #n(p, q) { return p + q; } call() { return this.#m() + this.#n(1, 2); } same(o) { return this.#m === o.#m; } kind() { return typeof this.#m; } write() { try { this.#m = 1; } catch (e) { return e.name; } return 'written'; } } var a = new A(); print(a.call(), a.same(new A()), a.kind(), a.write());",
    "class A { #v = 1; get #g() { return this.#v; } set #g(x) { this.#v = x * 2; } get #ro() { return 'ro'; } set #wo(x) { this.#v = x; } run() { var out = [this.#g]; this.#g = 5; out.push(this.#g, this.#ro); try { this.#ro = 1; } catch (e) { out.push(e.name); } try { out.push(this.#wo); } catch (e) { out.push(e.name); } this.#wo = 9; out.push(this.#v); return out.join(); } } print(new A().run());",
    "class A { static #count = 0; static #bump() { return ++A.#count; } static get #twice() { return A.#count * 2; } static set #twice(v) { A.#count = v / 2; } static run() { var out = [A.#bump(), A.#bump(), A.#twice]; A.#twice = 20; out.push(A.#count, this.#count); return out.join(); } } print(A.run(), Object.getOwnPropertyNames(A).join());",
    "class A { #x = 1; static has(o) { return #x in o; } static read(o) { try { return o.#x; } catch (e) { return e.name; } } static write(o) { try { o.#x = 2; return 'written'; } catch (e) { return e.name; } } } print(A.has(new A()), A.has({}), A.has(A), A.read(new A()), A.read({}), A.write({}), A.read(Object.create(new A()))); try { A.has(1); } catch (e) { print(e.name); } try { A.read(null); } catch (e) { print(e.name); } try { A.read(1); } catch (e) { print(e.name); }",
    "function make() { return class { #x = 1; static has(o) { return #x in o; } static read(o) { return o.#x; } }; } var A = make(), B = make(); var a = new A(); print(A.has(a), B.has(a), A.read(a)); try { B.read(a); } catch (e) { print(e.name); } var list = []; for (var i = 0; i < 3; i++) list.push(class { #v = i; static v(o) { return o.#v; } static has(o) { return #v in o; } }); var o1 = new list[1](); print(list[1].v(o1), list[0].has(o1), list[2].has(o1), list[1].has(o1));",
    "class A { #x = 1; freeze() { Object.freeze(this); this.#x = 2; return this.#x; } bump() { this.#x += 10; this.#x++; ++this.#x; this.#x--; this.#x *= 2; return this.#x; } post() { return [this.#x++, this.#x--, this.#x].join(); } } var a = new A(); print(a.bump(), a.post(), a.freeze(), Object.isFrozen(a));",
    "class A { #x = null; #y = 0; #z = 5; run() { this.#x ??= 'set'; this.#y ||= 'or'; this.#z &&= 'and'; this.#x ??= 'again'; return [this.#x, this.#y, this.#z].join(); } } print(new A().run());",
    "function Base(o) { return o; } class A extends Base { #p = 5; static get(o) { return o.#p; } static has(o) { return #p in o; } } var plain = {}; new A(plain); print(A.get(plain), A.has(plain), Object.keys(plain).length); try { new A(plain); print('twice'); } catch (e) { print(e.name); } var arr = [1, 2]; new A(arr); print(A.get(arr), arr.length, Object.keys(arr).join()); var f = function () {}; new A(f); print(A.get(f));",
    "function Base(o) { return o; } class A extends Base { #m() { return 'm'; } static call(o) { return o.#m(); } } var plain = {}; new A(plain); print(A.call(plain)); try { new A(plain); print('twice'); } catch (e) { print(e.name); }",
    "class Outer { #x = 'outer'; static make() { return class Inner { #x = 'inner'; static read(o) { return o.#x; } static has(o) { return #x in o; } }; } static read(o) { return o.#x; } } var Inner = Outer.make(); var o = new Outer(), i = new Inner(); print(Outer.read(o), Inner.read(i), Inner.has(o)); try { Inner.read(o); } catch (e) { print(e.name); } try { Outer.read(i); } catch (e) { print(e.name); }",
    "class Outer { #x = 'outer'; #y = 'y'; inner() { var self = this; return class { #y = 'inner y'; read() { return self.#x + ' ' + this.#y; } other() { try { return self.#y; } catch (e) { return e.name; } } }; } } var I = new Outer().inner(); print(new I().read(), new I().other());",
    "class A { #x = 1; arrow() { return (() => this.#x)(); } nested() { var self = this; function f() { return self.#x; } return f(); } later() { var self = this; return function () { return self.#x += 1; }; } } var a = new A(); var later = a.later(); print(a.arrow(), a.nested(), later(), later());",
    "var log = []; class A { #a = (log.push('a'), 1); b = (log.push('b'), this.#a + 1); #c = (log.push('c'), this.b + this.#a); static #s = (log.push('s'), 's'); read() { return [this.#a, this.b, this.#c].join(); } } log.push('made'); print(new A().read(), log.join());",
    "class A { a = this.early(); #late = 1; early() { try { return this.#late; } catch (e) { return e.name; } } has() { return #late in this; } } var a = new A(); print(a.a, a.has());",
    "class P { constructor() { this.seen = this.peek(); } peek() { return 'parent'; } } class C extends P { #own = 'ready'; peek() { try { return this.#own; } catch (e) { return e.name; } } } var c = new C(); print(c.seen, c.peek());",
    "class P { #p = 'p'; readP() { return this.#p; } static hasP(o) { return #p in o; } } class C extends P { #c = 'c'; readC() { return this.#c + this.readP(); } static hasC(o) { return #c in o; } } var c = new C(), p = new P(); print(c.readC(), P.hasP(c), C.hasC(c), C.hasC(p), P.hasP(p));",
    "class P { greet() { return 'hello'; } static greet() { return 'static hello'; } } class C extends P { #m() { return super.greet() + ' m'; } static #s() { return super.greet() + ' s'; } get #g() { return super.greet() + ' g'; } run() { return this.#m() + ', ' + this.#g; } static run() { return C.#s(); } } print(new C().run(), C.run());",
    "class A { #m() {} get #g() { return 1; } set #g(v) {} static #s() {} #f = function () {}; #a = () => {}; #k = class {}; names() { var d = Object.getOwnPropertyDescriptor; return [this.#m.name, A.#s.name, this.#f.name, this.#a.name, this.#k.name].join(); } static s() { return A.#s.name; } } print(new A().names(), A.s());",
    "class A { static #m() { return 'static m'; } static #f = 'static f'; static call() { return this.#m(); } static field() { return this.#f; } } class B extends A {} print(A.call(), A.field()); try { B.call(); } catch (e) { print(e.name); } try { B.field(); } catch (e) { print(e.name); }",
    "var log = []; class A { #x = 1; static write(o) { try { o.#x = (log.push('value'), 2); } catch (e) { log.push(e.name); } } static call(o) { try { o.#m((log.push('argument'), 1)); } catch (e) { log.push(e.name); } } #m() {} static target() { try { (log.push('object'), null).#x; } catch (e) { log.push(e.name); } } } A.write({}); A.call({}); A.target(); print(log.join());",
    "class A { #x = 7; static read(o) { return o?.#x; } static deep(o) { return o?.a?.#x; } static call(o) { return o?.#m(); } #m() { return 'called'; } } var a = new A(); print(A.read(a), A.read(null), A.read(undefined), A.deep({ a: a }), A.deep({}), A.call(a), A.call(null)); try { A.read({}); } catch (e) { print(e.name); }",
    "class A { #m() { return this; } static pull(o) { return o.#m; } } var m = A.pull(new A()); print(m.call(5) === 5, typeof m, m.call('s'), (function () { 'use strict'; return m(); })());",
    "class A { #x = 1; static swap(a, b) { var t = a.#x; a.#x = b.#x; b.#x = t; } static of(v) { var a = new A(); a.#x = v; return a; } get x() { return this.#x; } } var p = A.of('p'), q = A.of('q'); A.swap(p, q); print(p.x, q.x, new A().x);",
    "class A { #x; constructor(x) { this.#x = x; } equals(o) { return #x in o && this.#x === o.#x; } } print(new A(1).equals(new A(1)), new A(1).equals(new A(2)), new A(1).equals({}));",
    "class A { static #x = 1; static m() { return class B { static read() { return A.#x; } static #x = 2; static own() { return B.#x; } }; } } var B = A.m(); print(B.own()); try { print(B.read()); } catch (e) { print(e.name); }",
    "class A { #a = 1; #b = 2; sum() { var t = 0; for (var i = 0; i < 100; i++) t += this.#a + this.#b; return t; } } print(new A().sum());",
    "class A { #v = 1; get value() { return this.#v; } set value(n) { this.#v = n; } } var a = new A(); a.value = 3; var o = Object.create(a); try { o.value; } catch (e) { print(e.name); } print(a.value, Object.getOwnPropertyNames(A.prototype).join());",
    // Written after the code, to break it.
    "class A { set #a(v) { this.kept = v; } get #a() { return 'got ' + this.kept; } static get #only() { return 'only'; } static bump() { try { A.#only += 1; } catch (e) { return e.name + ' ' + A.#only; } } run() { this.#a = 1; this.#a += '!'; return this.#a; } } print(new A().run(), A.bump());",
    "var x = 'variable'; class A { #x = 'private'; read() { var y = x; return [x, this.#x, y].join(); } static x() { return x; } } print(new A().read(), A.x());",
    "class A { static #secret() { return 'only static'; } static open() { return A.#secret(); } } print(A.open(), Object.getOwnPropertyNames(A).join(), new A() instanceof A);",
    "class P { constructor() { this.order = ['parent']; } } class C extends P { #m() { return 'method'; } #f = this.#m() + ' ready'; constructor() { super(); this.order.push(this.#f); } } class D extends P { #g = 'default'; #h() { return this.#g; } show() { return this.#h(); } } print(new C().order.join(), new D().show());",
    "class Node { #next = null; #value; constructor(v, next) { this.#value = v; this.#next = next || null; } static sum(n) { var t = 0; while (n) { t += n.#value; n = n.#next; } return t; } second() { return this.#next.#value; } deep() { return this.#next?.#next?.#value; } } var list = new Node(1, new Node(2, new Node(3))); print(Node.sum(list), list.second(), list.deep(), new Node(9).deep());",
    "class A { #f = function () { return this; }; #g = () => this; #o = { inner: 1 }; run() { return [this.#f() === this, this.#g() === this, this.#o?.inner, this.#o?.missing?.deep, (this.#f)() === this].join(); } } print(new A().run());",
    "class A { #x = 1; static test(o) { return [#x in o && o.#x, !(#x in o), #x in o ? 'yes' : 'no'].join(); } } print(A.test(new A()), A.test({}));",
    "class A { #count = 0; #m() {} get #g() { return 1; } run() { var out = []; this.#count++; this.#count--; out.push(this.#count); try { this.#m &&= 1; } catch (e) { out.push(e.name); } try { this.#g++; } catch (e) { out.push(e.name); } try { this.#m ||= 1; out.push('kept'); } catch (e) { out.push(e.name); } try { this.#g &&= 2; } catch (e) { out.push(e.name); } return out.join(); } } print(new A().run());",
    "class A { #x = 1; #y = 2; static copy(o) { return Object.assign({}, o); } static names(o) { var seen = []; for (var k in o) seen.push(k); return seen.join(); } visible = true; } var a = new A(); print(Object.keys(A.copy(a)).join(), A.names(a), Object.entries ? 'entries' : 'none');",
    "var classes = []; for (var i = 0; i < 3; i++) { classes.push(class { #id = i; static #made = 0; static make() { this.#made++; return new this(); } static made() { return this.#made; } id() { return this.#id; } static same(o) { return #id in o; } }); } var a = classes[0].make(), b = classes[2].make(); classes[2].make(); print(a.id(), b.id(), classes[0].made(), classes[2].made(), classes[1].made(), classes[0].same(b), classes[2].same(b));",
    "class A { #a = 1; #b = 2; #c = 3; #d = 4; #e = 5; #f = 6; #g = 7; #h = 8; sum() { return this.#a + this.#b * 10 + this.#c * 100 + this.#d * 1000 + this.#e * 10000 + this.#f * 100000 + this.#g * 1000000 + this.#h * 10000000; } swap() { var t = this.#a; this.#a = this.#h; this.#h = t; return this; } } print(new A().sum(), new A().swap().sum());",
    "class A { #v = 1; make() { return class B { #v = 2; outer(o) { try { return o.#v; } catch (e) { return e.name; } } }; } } var a = new A(); var B = a.make(); print(new B().outer(a), new B().outer(new B()));",
    "class A { #v = 1; make() { var self = this; return class B { #w = 2; both() { return self.#v + this.#w; } static has(o) { return [#v in o, #w in o].join(); } }; } } var a = new A(); var B = a.make(); print(new B().both(), B.has(a), B.has(new B()));",
    "class A { #x = 1; constructor(f = () => this.#x) { this.f = f; } method(g = (o) => #x in o) { return g(this); } } var a = new A(); print(a.f(), a.method());",
    "class A { static #a = 1; static #b = A.#a + 1; static #c = (() => A.#b + 1)(); static all() { return [A.#a, A.#b, A.#c].join(); } static { A.#a = 10; } } print(A.all());",
    "class A { static #early = A.probe(); static probe() { try { return A.#late; } catch (e) { return e.name; } } static #late = 'late'; static both() { return [A.#early, A.#late].join(); } } print(A.both());",
    "class A { #x = 1; static typ(o) { try { return typeof o.#x; } catch (e) { return e.name; } } static neg(o) { try { return -o.#x; } catch (e) { return e.name; } } static spreadless(o) { return [o.#x, o.#x + 1].length; } } print(A.typ(new A()), A.typ({}), A.neg(new A()), A.neg(undefined), A.spreadless(new A()));",
    "class A { #list = [1, 2, 3]; #obj = { a: { b: 2 } }; run() { this.#list[0] = 10; this.#list.push(4); this.#obj.a.b++; delete this.#obj.a; return [this.#list.join(), this.#list.length, 'a' in this.#obj, this.#list[1]++, this.#list[1]].join(' '); } } print(new A().run());",
    "class Counter { static #count = 0; static #names = []; #id; constructor(name) { this.#id = Counter.#count++; Counter.#names.push(name); } get id() { return this.#id; } static get names() { return Counter.#names.join(); } } var c1 = new Counter('a'), c2 = new Counter('b'); print(c1.id, c2.id, Counter.names);",
    "var made = 0; class A { #x = ++made; static f(o) { return o.#x; } } function Wrap() { return new A(); } var w = new Wrap(), v = new A(); print(A.f(w), A.f(v), w instanceof A, made);",
    "class A { #m() { return 1; } static check(o) { return #m in o; } } class B extends A { #m() { return 2; } static check(o) { return #m in o; } static call(o) { return o.#m(); } } var b = new B(), a = new A(); print(A.check(b), B.check(b), B.check(a), B.call(b)); try { B.call(a); } catch (e) { print(e.name); }",
    "var o = { toString() { return 'obj'; } }; class A { static #k = 'static'; #k2 = 'x'; static m() { return `${A.#k} ${o}`; } n() { return this.#k2 + this.#k2.length + this.#k2[0]; } } print(A.m(), new A().n());",
    "class A { #x = 1; get [('comp' + 'uted')]() { return this.#x; } static ['s' + 1]() { return new A().#x; } ['m' + 2]() { return (() => this.#x * 2)(); } } var a = new A(); print(a.computed, A.s1(), a.m2());",
];

#[test]
fn private_names_answer_as_chrome_does() {
    as_chrome("PRIVATE_NAMES", PRIVATE_NAMES.iter().map(|p| (*p).to_owned()).collect());
}

/// Where the fork is wrong about a private name, with the answers of Chrome for Testing 148.0.7778.216: an object
/// that cannot be extended still takes a private field (the fork throws), and a field that writes a private static
/// of its class (the fork gives no answer).
const PRIVATE_NAMES_AS_CHROME: &[(&str, &str)] = &[
    (
        "function Base(o) { return o; } class A extends Base { #p = 5; static has(o) { return #p in o; } } var fixed = Object.preventExtensions({}); try { new A(fixed); print('added', A.has(fixed)); } catch (e) { print(e.name, A.has(fixed)); } var frozen = Object.freeze({}); try { new A(frozen); print('added', A.has(frozen)); } catch (e) { print(e.name, A.has(frozen)); }",
        "added true\nadded true\n# ok\n",
    ),
    (
        "var A = class { static #made = 0; #id = ++A.#made; static count() { return A.#made; } id() { return this.#id; } }; var a = new A(), b = new A(); print(a.id(), b.id(), A.count());",
        "1 2 2\n# ok\n",
    ),
    // A frozen object takes private methods, fields and accessors too.
    (
        "function Base(o) { return o; } class A extends Base { #m() { return 'm'; } #f = 'f'; get #g() { return 'g'; } static read(o) { return o.#m() + o.#f + o.#g; } } var sealed = Object.freeze({ own: 1 }); new A(sealed); print(A.read(sealed), Object.isFrozen(sealed), Object.keys(sealed).join()); var s = function () {}; new A(s); print(A.read(s), s.length);",
        "mfg true own\nmfg 0\n# ok\n",
    ),
];

#[test]
fn private_names_answer_as_chrome_does_where_the_fork_is_wrong() {
    for (source, expected) in PRIVATE_NAMES_AS_CHROME {
        let got = on_script_thread(move || SgEngine::new().try_run(source).map(|o| o.render()));
        assert_eq!(got.as_deref(), Ok(*expected), "{source}");
    }
}

#[test]
fn super_targets_and_object_literal_super_match_chrome() {
    let cases = [
        // Update, compound assign, and logical assign on super properties (key evaluated once).
        (
            "var keys = 0; var k = { toString() { keys++; return 'x'; } }; class B { x = 10; } B.prototype.x = 5; B.prototype.z = 1; class D extends B { m() { var a = super.x++; var b = ++super[k]; super.x += 3; super.y ??= 7; super.y ||= 99; super.z &&= 8; return [a, b, this.x, this.y, this.z, keys].join(); } } print(new D().m());",
            "5,6,8,99,8,1\n# ok\n",
        ),
        // Destructuring, for-in, and for-of targeting super properties.
        (
            "class B {} B.prototype.a = 0; class D extends B { m() { [super.a, ...super.rest] = [1, 2, 3]; ({ p: super.p } = { p: 4 }); var seen = []; for (super.k in { u: 1, v: 2 }) seen.push(this.k); for (super.v of [9, 8]) seen.push(this.v); return [this.a, this.rest.join(':'), this.p, seen.join()].join('|'); } } print(new D().m());",
            "1|2:3|4|u,v,9,8\n# ok\n",
        ),
        // Optional chaining starting from super.
        (
            "class B { m() { return this.tag; } } B.prototype.obj = { z: 42 }; B.prototype.nil = null; class D extends B { tag = 'ok'; run() { return [super.m?.(), super.missing?.(), super.obj?.z, super.nil?.z].join(); } } print(new D().run());",
            "ok,,42,\n# ok\n",
        ),
        // `delete super.x` and `delete super[k]` throw ReferenceError after evaluating key.
        (
            "var log = []; class B {} class D extends B { m() { try { delete super.x; } catch (e) { log.push(e.name); } try { delete super[{ toString() { log.push('key'); return 'y'; } }]; } catch (e) { log.push(e.name); } } } new D().m(); print(log.join());",
            "ReferenceError,key,ReferenceError\n# ok\n",
        ),
        // Object literal methods, accessors, arrows, computed key outer super, and sloppy read-only assign.
        (
            "var proto = { v: 10, greet() { return 'hi ' + this.name; } }; var o = { __proto__: proto, name: 'sg', m() { return super.greet() + ':' + (() => super.v)(); }, get g() { return super.v + 1; }, set g(x) { super.v = x; } }; print(o.m(), o.g); o.g = 25; print(o.v, proto.v);",
            "hi sg:10 11\n25 10\n# ok\n",
        ),
        (
            "var proto = {}; Object.defineProperty(proto, 'ro', { value: 1, writable: false }); var o = { __proto__: proto, sloppy() { super.ro = 2; return this.ro; }, strict() { 'use strict'; try { super.ro = 2; return 'ok'; } catch (e) { return e.name; } } }; print(o.sloppy(), o.strict());",
            "1 TypeError\n# ok\n",
        ),
        (
            "class B { static key = 'k'; } class D extends B { static make() { return { __proto__: { val: 7 }, [super.key]() { return super.val; } }; } } print(D.make().k());",
            "7\n# ok\n",
        ),
    ];
    on_script_thread(move || {
        for (source, expected) in cases {
            for stress in [0, 1] {
                assert_eq!(
                    SgEngine::with_stress(stress).try_run(source).map(|o| o.render()).as_deref(),
                    Ok(expected),
                    "{source}"
                );
            }
        }
    });
}

#[test]
fn delete_names_optional_chains_and_sloppy_class_keys_match_chrome() {
    let cases = [
        // `delete` of identifiers in sloppy mode (local var, param, global configurable, non-configurable, undeclared).
        (
            "var g = 1; globalThis.cfg = 2; function f(p) { var local = 3; return [delete p, delete local, delete g, delete cfg, 'cfg' in globalThis, delete neverDeclared].join(); } print(f(1));",
            "false,false,true,true,false,true\n# ok\n",
        ),
        // `delete` of optional chains (normal, short-circuited, nested, computed key skipped, call, strict frozen).
        (
            "var o = { a: 1, b: { c: 2 }, f() { return 5; } }; var n = null; var side = 0; print(delete o?.a, 'a' in o, delete o?.b.c, 'c' in o.b, delete n?.a.b, delete n?.[side++], side, delete o?.f());",
            "true false true false true true 0 true\n# ok\n",
        ),
        (
            "'use strict'; var f = Object.freeze({ x: 1 }); var n = null; var out = [delete n?.x]; try { delete f?.x; out.push('ok'); } catch (e) { out.push(e.name); } print(out.join());",
            "true,TypeError\n# ok\n",
        ),
        // Sloppy class computed keys and heritage run in strict mode (writes/deletes throw TypeError on frozen objects).
        (
            "var o = {}; class C { [o.k = 'm']() { return 42; } } print(o.k, new C().m());",
            "m 42\n# ok\n",
        ),
        (
            "var f = Object.freeze({ x: 1 }); var out = []; try { class C { [f.x = 2]() {} } out.push('ok'); } catch (e) { out.push(e.name); } try { class D { [delete f.x]() {} } out.push('ok'); } catch (e) { out.push(e.name); } try { class E extends (f.x = 3, Object) {} out.push('ok'); } catch (e) { out.push(e.name); } f.x = 4; out.push(f.x); print(out.join());",
            "TypeError,TypeError,TypeError,1\n# ok\n",
        ),
    ];
    on_script_thread(move || {
        for (source, expected) in cases {
            for stress in [0, 1] {
                assert_eq!(
                    SgEngine::with_stress(stress).try_run(source).map(|o| o.render()).as_deref(),
                    Ok(expected),
                    "{source}"
                );
            }
        }
    });
}
