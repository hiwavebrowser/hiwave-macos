//! Destructuring: array and object patterns wherever a pattern may stand.
use super::*;

/// Destructuring by an object pattern, wherever a pattern may stand: the order keys are read and targets are taken
/// in, defaults and their names, computed keys, the rest of an object, and what will not destructure.
const DESTRUCTURING: &[&str] = &[
    "var {a, b} = {a: 1, b: 2}; print(a, b); var {c: d, e = 5, f: g = 6, h: {i}} = {c: 3, h: {i: 4}}; print(d, e, g, i, typeof c, typeof h); let {j, ...k} = {j: 1, x: 2, y: 3}; print(j, Object.keys(k).join(), k.x + k.y); const {length} = [1, 2, 3]; print(length);",
    "var o = {}; var a, b; ({a, b} = {a: 1, b: 2}); print(a, b); ({a: o.x, b: o['y'], c: o.z = 9} = {a: 3, b: 4}); print(o.x, o.y, o.z); var r = ({a} = {a: 7, q: 1}); print(a, r.q); ({...o.rest} = {m: 1, n: 2}); print(Object.keys(o.rest).join()); ({} = {a: 1}); print('ok');",
    "var key = 'dyn'; var {[key]: v, ['a' + 'b']: w = 2} = {dyn: 1}; print(v, w); var n = 0; var {[n++]: x, [n++]: y} = ['zero', 'one']; print(x, y, n); var s = Symbol('s'); var {[s]: z} = {[s]: 'sym'}; print(z); var {0: first, 1: second} = [10, 20]; print(first, second);",
    "var log = []; var src = {get a() { log.push('get a'); return undefined; }, get b() { log.push('get b'); return 2; }}; var {a = (log.push('default a'), 1), b = (log.push('default b'), 9)} = src; print(a, b, log.join(' | '));",
    "var log = []; function k(x) { log.push('key ' + x); return x; } var src = {get p() { log.push('get p'); return 1; }, get q() { log.push('get q'); return 2; }}; var t = {}; ({[k('p')]: t[(log.push('target p'), 'a')], [k('q')]: t[(log.push('target q'), 'b')]} = src); print(t.a, t.b); print(log.join(' | '));",
    "function t(f) { try { f(); print('ok'); } catch (e) { print(e instanceof TypeError); } } t(function () { var {a} = null; }); t(function () { var {a} = undefined; }); t(function () { var {} = null; }); t(function () { var {a} = 5; print(a); }); t(function () { var {length} = 'abc'; print(length); }); t(function () { var {a: {b}} = {a: undefined}; }); t(function () { ({} = undefined); }); t(function () { var {...r} = null; });",
    "var {a, ...rest} = {a: 1, b: 2, [Symbol.for('s')]: 3, 5: 'five'}; print(Object.keys(rest).join(), rest[Symbol.for('s')], Object.getOwnPropertySymbols(rest).length); var proto = {inherited: 1}; var o = Object.create(proto); o.own = 2; Object.defineProperty(o, 'hidden', {value: 3, enumerable: false}); var {...copy} = o; print(Object.keys(copy).join(), copy.inherited, copy.hidden, Object.getPrototypeOf(copy) === Object.prototype);",
    "var log = []; var src = {get a() { log.push('a'); return 1; }, get b() { log.push('b'); return 2; }, get c() { log.push('c'); return 3; }}; var {b, ...rest} = src; print(b, log.join(), Object.keys(rest).join()); var d = Object.getOwnPropertyDescriptor(rest, 'a'); print(d.value, d.writable, d.enumerable, d.configurable, typeof d.get);",
    "function f({a, b = 2}, {c: [d, e]} = {c: [3, 4]}, ...[g, h]) { return [a, b, d, e, g, h].join(); } print(f({a: 1}), f({a: 1, b: 9}, {c: [8, 7]}, 6, 5), f.length); var g = ({x, y: {z}}) => x + z; print(g({x: 1, y: {z: 2}})); try { f(); } catch (e) { print(e instanceof TypeError); } class K { m({v} = {v: 'dflt'}) { return v; } static s([w]) { return w; } } print(new K().m(), new K().m({v: 1}), K.s([2]));",
    "var {a = b, b = 1} = {a: 5}; print(a, b); try { let {c = d, d = 1} = {}; } catch (e) { print(e instanceof ReferenceError); } try { let {e = e} = {}; } catch (e2) { print(e2 instanceof ReferenceError); } function f({p = q, q = 2} = {}) { return p + q; } try { f(); } catch (e) { print(e instanceof ReferenceError); } print(f({p: 1}));",
    "var {a = function () {}, b = () => 1, c = class {}, d: e = function () {}, f = function named() {}} = {}; print(a.name, b.name, c.name, e.name, f.name); var [g = function () {}, h = class {}] = []; print(g.name, h.name); var x, y; ({x = function () {}, k: y = () => 2} = {}); print(x.name, y.name);",
    "'use strict'; var o = Object.freeze({a: 1}); try { ({a: o.a} = {a: 2}); } catch (e) { print(e instanceof TypeError); } try { ({q: undeclared_name} = {q: 1}); } catch (e) { print(e instanceof ReferenceError); } const c = 1; try { ({c} = {c: 2}); } catch (e) { print(e instanceof TypeError); } try { [c] = [3]; } catch (e) { print(e instanceof TypeError); } print(c, o.a);",
    "var out = []; for (var {a, b = 'B'} of [{a: 1}, {a: 2, b: 3}]) out.push(a + ':' + b); print(out.join()); for (let {k, v: [x]} of [{k: 'p', v: [1]}]) out.push(k + x); print(out.join()); var t = {}; for ({a: t.a} of [{a: 'last'}]) ; print(t.a); for (var {length: n} in {abc: 1, de: 2}) out.push(n); print(out.join()); try { throw {code: 7, info: {why: 'w'}}; } catch ({code, info: {why}}) { print(code, why); }",
    "var fns = []; for (let {i} of [{i: 0}, {i: 1}, {i: 2}]) fns.push(function () { return i; }); print(fns.map(function (f) { return f(); }).join()); for (const [a, {b}] of [[1, {b: 2}]]) { fns.push(() => a + b); } print(fns[3]()); for (let [i, n] = [0, 2]; i < n; i++) fns.push(() => i); print(fns[4](), fns[5]());",
    "var a = 1, b = 2, c = 3; [a, b, c] = [c, a, b]; print(a, b, c); var o = {p: 1, q: 2}; ({p: o.q, q: o.p} = o); print(o.p, o.q); var arr = [1, 2, 3]; [arr[2], arr[0]] = arr; print(arr.join()); var i = 0; var z = []; [z[i++], z[i++]] = ['x', 'y']; print(z.join(), i); var [[m, n] = [8, 9], {u, w} = {u: 6, w: 5}] = []; print(m, n, u, w);",
    "var r = (function () { var x; return [x = 5] = [undefined]; })(); print(Array.isArray(r), r.length, r[0]); var s; var t = ({s} = 5); print(t, s); var q = ([] = ['value']); print(q); function f() { return ({a: this.v} = {a: 'set'}); } var holder = {f: f}; holder.f(); print(holder.v); print(typeof ([,] = [1]), (function ({}) { return 'empty pattern'; })(1));",
    "var {constructor: bc} = false; print(bc === Boolean); var {valueOf: vo} = true; print(vo === Boolean.prototype.valueOf); var {a} = function () {}; print(a); var {name, length} = function fn(x, y) {}; print(name, length); var {constructor: {name: cn}} = []; print(cn); var {x = 'dflt'} = {x: null}; print(x); var {y = 'dflt'} = {y: undefined}; print(y); var {z = 'dflt'} = Object.create({z: 'proto'}); print(z);",
    "var log = []; function t(n) { log.push(n); return {}; } function k() { log.push('key'); return 'a'; } function go(f) { log = []; try { f(); print('no error', log.join()); } catch (e) { print(e instanceof TypeError, log.join()); } } go(function () { ({a: t('target').x} = null); }); go(function () { ({...t('rest').x} = null); }); go(function () { ({[k()]: t('target').x} = null); }); go(function () { ({} = null); }); go(function () { ({a: t('one').x, b: t('two').y} = undefined); }); go(function () { ({a: t('target').x = t('default')} = 5); }); go(function () { var {...r} = null; }); go(function () { var {[k()]: v} = undefined; });",
    "function f({a = 1, b = [], c = {k: -1}, ['d']: d = 'dd', e = !0, g = void 0, h = (null)}, i) { return [a, b.length, c.k, d, e, g, h, i, f.length].join(); } print(f({}, 2), f({a: 0, b: [1], d: undefined}, 3)); function g([a = 'x', [b = null] = [], ...c], d) { return [a, b, c.length, d, g.length].join(); } print(g([], 1), g([1, [2], 3, 4]));",
    "function f({a = 1}, b) {} function g({a}, [b], c = 1, d) {} function h({a = 1} = {}, b) {} var k = ({a = 1}, b) => a; print(f.length, g.length, h.length, k.length, k({}), k({a: 5}));",
    "function f({}, a = function () {}) { return a.name; } function g({a, b}, c = function () {}, [d] = [], e = class {}, h = () => 1) { return [c.name, e.name, h.name, a, b, d].join(); } print(f({}), g({a: 1, b: 2}));",
    "var a, b; ({0: a, 1: b} = 'xy'); var {0: c, [1]: d, ...r} = [7, 8, 9, 10]; var o = {}; ({k: o.p, 0: o.q} = {k: 1, 0: 2}); try { var {0: e} = null; } catch (err) { print(err instanceof TypeError); } var big = {}; for (var i = 0; i < 300; i++) big['k' + i] = i; var {k0, k1, k2, k3, k4, k5, k6, k7, k8, k9, ...rest} = big; print(a, b, c, d, Object.keys(r), o.p, o.q, Object.keys(rest).length, rest.k10, rest.k299, 'k9' in rest);",
];

#[test]
fn destructuring_answers_as_chrome_does() {
    as_chrome("DESTRUCTURING", DESTRUCTURING.iter().map(|p| (*p).to_owned()).collect());
}

/// A default or a computed key inside a parameter's pattern is a parameter expression: the parameters after it are
/// not ready while it runs and the body's names are not in its scope. Matches Chrome 148 semantics on all 9 cases.
#[test]
fn expressions_inside_parameter_patterns_follow_parameter_scope() {
    let cases = [
        ("function f({a = b}, b) { return a; } try { print(f({}, 1)); } catch (e) { print(e.name); }", "ReferenceError\n# ok\n"),
        ("function f([a = b], b) { return a; } try { print(f([], 1)); } catch (e) { print(e.name); }", "ReferenceError\n# ok\n"),
        ("function f({[b]: a}, b) { return a; } try { print(f({k: 5}, 'k')); } catch (e) { print(e.name); }", "ReferenceError\n# ok\n"),
        ("var x = 'outer'; function f({a = x}) { var x = 1; return a; } try { print(f({})); } catch (e) { print(e.name); }", "outer\n# ok\n"),
        ("var x = 'outer'; function f({a = x}) { let x = 1; return a; } try { print(f({})); } catch (e) { print(e.name); }", "outer\n# ok\n"),
        ("function f({a, s = () => a}) { var a = 2; return s(); } print(f({a: 1}));", "1\n# ok\n"),
        ("function f({a, s = () => a}) { function a() {} return typeof s(); } print(f({a: 1}));", "number\n# ok\n"),
        ("function f({a = function () { return 1; }}) { return a(); } print(f({}));", "1\n# ok\n"),
        ("var f = ({a = Math.PI}) => a; print(f({}));", "3.141592653589793\n# ok\n"),
        ("function f([a = () => b], b) { var b = 99; return a(); } print(f([], 7));", "7\n# ok\n"),
    ];
    super::on_script_thread(move || {
        for (source, expected) in cases {
            for stress in [0, 1] {
                assert_eq!(
                    sg_engine::SgEngine::with_stress(stress)
                        .try_run(source)
                        .map(|o| o.render())
                        .as_deref(),
                    Ok(expected),
                    "{source}"
                );
            }
        }
    });
}

/// A number as a pattern's first key may have been written `0` or `[0]`: the parser gives both as one, and Chrome
/// asks whether there is an object at different moments for the two. With a property as the target, which is worked
/// out between those moments, the program stops.
const NUMBER_FIRST: &[&str] = &[
    "var log = []; function t() { log.push('t'); return {}; } try { ({0: t().x} = null); } catch (e) { print(e.name, log.join()); }",
    "var o = {}; ({0: o.a, 1: o.b} = [1, 2]); print(o.a, o.b);",
];

#[test]
fn a_number_as_first_key_with_a_property_as_target_stops() {
    must_stop(NUMBER_FIRST);
}
