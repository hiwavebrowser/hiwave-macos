//! A function whose body has something that is not built is made all the same, and stops the program when it is
//! called. Before a call a program sees it as Chrome shows it.

use super::{as_chrome, must_stop, on_script_thread, BoaEngine, Engine, SgEngine};

/// Each has functions with something not built that are never called.
const WHEN_CALLED: &[&str] = &[
    "function f(a, b) { function* g() { yield 1; } return g; } print(typeof f, f.name, f.length, 'prototype' in f, Object.getOwnPropertyNames(f).sort().join());",
    "var o = { m(a) { return super.x; }, get p() { with (o) { return m; } }, set p(v) { async function z() {} } }; var d = Object.getOwnPropertyDescriptor(o, 'p');
     print(o.m.name, o.m.length, 'prototype' in o.m, d.get.name, d.get.length, d.set.name, d.set.length, Object.keys(o).join());",
    "class A { constructor(a, b) { this.g = function* () {}; } m(x) { return super.m(x); } static s() { async function z() {} return z; } get v() { return async () => 1; } }
     print(typeof A, A.name, A.length, A.prototype.m.name, A.prototype.m.length, A.s.name, Object.getOwnPropertyNames(A.prototype).join(), Object.getOwnPropertyNames(A).join());",
    "var a = (x, y = 1) => { with (x) { return y; } }; var b = function named(p, q, r) { return async function () {}; }; var c = () => function* () {};
     print(a.name, a.length, 'prototype' in a, b.name, b.length, 'prototype' in b, c.name, c.length, typeof a, typeof b, typeof c);",
    "function outer(n) { function inner(a) { with (a) { return n; } } return n > 0 ? inner.name + inner.length + typeof inner : inner; } print(outer(1), outer(2));",
    "var calls = 0; function good(x) { calls++; return x * 2; } function other(x) { function* never() {} return x; } print(good(2), good(3), calls, other.length, [1, 2, 3].map(good).join());",
    "var f = function (a) { return new.target ? 1 : a; }; var g = function () { label: function inner() {} }; print(f.length, f.name, g.name, g.length, f instanceof Function, Object.getPrototypeOf(g) === Function.prototype);",
    "class B { x = 1; m() { return 1; } } class D extends B { constructor() { super(); var g = function* () {}; } n() { return 2; } } print(D.name, D.length, Object.getPrototypeOf(D) === B, D.prototype.n(), new B().m(), new B().x);",
    "function f() { function* g() {} } var bound = f.bind(null, 1); print(bound.name, bound.length, typeof bound, f.hasOwnProperty('prototype'), f.prototype.constructor === f, Object.keys(f.prototype).length);",
    "var o = { f() { with (o) {} } }; var seen = []; for (var k in o) seen.push(k, typeof o[k]); print(seen.join(), JSON.stringify(o), String(Object.keys(o)));",
];

#[test]
fn a_function_with_something_not_built_looks_like_chromes_until_it_is_called() {
    as_chrome("WHEN_CALLED", WHEN_CALLED.iter().map(|p| (*p).to_owned()).collect());
}

/// These bodies now run. Keep comparing both heap modes, including the getter read after throw.
#[test]
fn with_runs_in_called_functions_and_while_naming_a_throw() {
    let programs = [
        "var o = { get p() { with (o) { return 1; } } }; print(o.p);",
        "var a = (x) => { with (x) { return 1; } }; print([1].map(a)[0]);",
        "var o = { toString() { with (o) {} return 'x'; } }; print('' + o);",
        "throw { get name() { with (this) { return 'n'; } } };",
    ];
    super::same(programs.into_iter().map(str::to_owned).collect());
}

/// The same kinds of function, called.
const MUST_STOP: &[&str] = &[
    "function f(a, b) { if (false) import('./a.js', { with: { type: 'json' } }); return 1; } print(f.name); f();",
    "var o = { m(a) { if (false) import('./a.js', { with: { type: 'json' } }); return 1; } }; print(o.m.length); o.m(1);",
    "var o = { get p() { if (false) import('./a.js', { with: { type: 'json' } }); return 1; } }; print(1); o.p;",
    "var o = { set p(v) { if (false) import('./a.js', { with: { type: 'json' } }); } }; print(1); o.p = 1;",
    "class A { constructor() { if (false) import('./a.js', { with: { type: 'json' } }); } } print(A.name); new A();",
    "class A { static s() { if (false) import('./a.js', { with: { type: 'json' } }); return 1; } } print(1); A.s();",
    "var a = (x) => { if (false) import('./a.js', { with: { type: 'json' } }); return 1; }; print(1); [1].map(a);",
    "function f() { if (false) import('./a.js', { with: { type: 'json' } }); } var bound = f.bind(null); print(1); bound();",
    "function f() { if (false) import('./a.js', { with: { type: 'json' } }); } print(1); try { f(); } catch (e) { print(2); } print(3);",
    "function f() { if (false) import('./a.js', { with: { type: 'json' } }); } print(1); new f();",
    "function f() { if (false) import('./a.js', { with: { type: 'json' } }); } print(1); f.call(null);",
    "function f() { if (false) import('./a.js', { with: { type: 'json' } }); } print(1); Reflect.apply(f, null, []);",
    "class B {} class D extends B { constructor() { super(); if (false) import('./a.js', { with: { type: 'json' } }); } } print(1); new D();",
    "function f(a = print(1)) { if (false) import('./a.js', { with: { type: 'json' } }); } f();",
    "var o = { toString() { if (false) import('./a.js', { with: { type: 'json' } }); return 'x'; } }; print(1); '' + o;",
];

#[test]
fn calling_a_function_with_something_not_built_stops_the_program() {
    must_stop(MUST_STOP);
}

/// The name of what a program threw is read after the program ended, and that runs the program's code too.
const NAMED_AFTER: &[&str] = &[
    "throw { get name() { if (false) import('./a.js', { with: { type: 'json' } }); return 'n'; } };",
    "function N() {} Object.defineProperty(N.prototype, 'name', { get() { if (false) import('./a.js', { with: { type: 'json' } }); return 'n'; } }); print(1); throw new N();",
];

#[test]
fn a_stop_while_naming_what_was_thrown_stops_the_program() {
    let answered = on_script_thread(|| {
        let mut answered = Vec::new();
        for source in NAMED_AFTER {
            // The fork runs it and ends with what was thrown, so it is a fair example.
            let fork = BoaEngine::new().expect("engine").run(source).render();
            assert!(fork.ends_with("# throw n\n"), "{source}\n{fork}");
            for stress in [0, 1] {
                if let Ok(outcome) = SgEngine::with_stress(stress).try_run(source) {
                    answered.push(format!("--- stress {stress}\n{source}\n{}", outcome.render()));
                }
            }
        }
        answered
    });
    assert!(answered.is_empty(), "{} answered:\n{}", answered.len(), answered.join("\n"));
}
