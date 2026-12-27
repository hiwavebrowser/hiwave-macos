//! `Proxy` and `Proxy.revocable`: `Object` / `Reflect` trap orders, Rules 1–3, Chrome 148 error texts,
//! `Array` / `JSON` / `toString` / `Error` / `Iterator.from` / `isPrototypeOf` integration,
//! and verification that every kept built-in marker still stops through a trap-free proxy.
use super::*;

const HELP: &str = "if (typeof makeProxy === 'undefined') { var _rev = new WeakMap(); globalThis.makeProxy = function (t, h) { return new Proxy(t, h); }; globalThis.makeRevocable = function (t, h) { var r = Proxy.revocable(t, h); _rev.set(r.proxy, r.revoke); return r.proxy; }; globalThis.revokeProxy = function (p) { _rev.get(p)(); }; }
function T(f) { try { var v = f(); return typeof v === 'string' ? JSON.stringify(v) : String(v); } catch (e) { return e.name + ': ' + e.message; } }
function N(f) { try { f(); return 'ok'; } catch (e) { return e.name; } }
";

const OBJECT_REFLECT: &[&str] = &[
    // Object.* trap orders (from LATER_PROXY[0]).
    r"var r = []; var log = function (t, h) { return makeProxy(t, makeProxy(h || {}, {get: function (o, k) { r.push(k); return o[k]; }})); }; var show = function (n) { print(n + ': ' + r.join()); r = []; }; var o = {b: 1, a: 2, 1: 3}; print(JSON.stringify(Object.keys(log(o)))); show('keys'); print(JSON.stringify(Object.values(log(o)))); show('values'); print(JSON.stringify(Object.entries(log(o)))); show('entries'); print(JSON.stringify(Object.assign({}, log(o)))); show('assign from'); print(Object.assign(log({}), {x: 1}) !== o); show('assign to'); Object.freeze(log({p: 1})); show('freeze'); Object.seal(log({p: 1})); show('seal'); Object.isFrozen(log(Object.freeze({p: 1}))); show('isFrozen'); Object.isSealed(log(Object.seal({p: 1}))); show('isSealed'); Object.getOwnPropertyDescriptors(log(o)); show('descriptors'); Object.hasOwn(log(o), 'a'); show('hasOwn'); Object.defineProperties(log({}), log({z: {value: 1}})); show('defineProperties'); Object.fromEntries([log(['k', 1])]); show('fromEntries'); Object.getOwnPropertyNames(log(o)); show('names'); Object.prototype.toString.call(log([])); show('toString'); log({}).__defineGetter__('x', function () { return 1; }); show('defineGetter'); log({}).__lookupGetter__('x'); show('lookupGetter'); log({}).__lookupSetter__('x'); show('lookupSetter');",
    // Reflect.* trap orders (from LATER_PROXY[1]).
    r"var r = []; var H = makeProxy({}, {get: function (o, k) { r.push(k); }}); var p = makeProxy({a: 1}, H), f = makeProxy(function (x) { return x; }, H); var show = function (n) { print(n + ': ' + r.join()); r = []; }; print(Reflect.get(p, 'a')); show('get'); print(Reflect.set(p, 'a', 2)); show('set'); print(Reflect.set({}, 'a', 2, p)); show('set receiver'); print(Reflect.has(p, 'a')); show('has'); print(Reflect.deleteProperty(p, 'zz')); show('delete'); print(JSON.stringify(Reflect.ownKeys(p))); show('ownKeys'); print(Reflect.defineProperty(p, 'd', {value: 1, configurable: true})); show('define'); print(JSON.stringify(Reflect.getOwnPropertyDescriptor(p, 'a'))); show('descriptor'); print(Reflect.getPrototypeOf(p) === Object.prototype); show('getPrototypeOf'); print(Reflect.setPrototypeOf(p, null)); show('setPrototypeOf'); print(Reflect.isExtensible(p)); show('isExtensible'); print(Reflect.preventExtensions(p)); show('preventExtensions'); print(Reflect.apply(f, null, [7])); show('apply'); print(typeof Reflect.construct(f, [7])); show('construct');",
    // Rule 3 falsish refusals, frozen/immutable trap-free targets, strict assignments/deletes, and revoked proxies.
    r"var no = {set: function () { return false; }, deleteProperty: function () { return false; }, defineProperty: function () { return false; }, preventExtensions: function () { return false; }, setPrototypeOf: function () { return false; }}; var p = makeProxy({a: 1}, no); print(Reflect.set(p, 'a', 1), Reflect.deleteProperty(p, 'a'), Reflect.defineProperty(p, 'a', {}), Reflect.preventExtensions(p), Reflect.setPrototypeOf(p, null)); print(T(function () { return Object.assign(p, {a: 1}); })); print(T(function () { return Object.defineProperty(p, 'a', {}); })); print(T(function () { return Object.preventExtensions(p); })); print(T(function () { return Object.freeze(p); })); print(T(function () { return Object.seal(p); })); print(T(function () { return Object.setPrototypeOf(p, null); })); print(T(function () { 'use strict'; p.a = 1; })); print(T(function () { 'use strict'; delete p.a; })); var ft = Object.freeze({a: 1}); var pf = makeProxy(ft, {}); print(T(function () { return Object.assign(pf, {a: 2}); })); print(T(function () { return Object.assign(pf, {b: 1}); })); print(T(function () { return Object.defineProperty(pf, 'a', {value: 2}); })); print(T(function () { return Object.defineProperty(pf, 'b', {value: 1}); })); print(T(function () { return Object.setPrototypeOf(pf, null); })); print(T(function () { return Object.setPrototypeOf(makeProxy(Object.prototype, {}), {}); })); print(Reflect.setPrototypeOf(makeProxy(Object.prototype, {}), null), Reflect.setPrototypeOf(makeProxy(Object.prototype, {}), {})); var a = {}; var pa = makeProxy(a, {}); print(Reflect.setPrototypeOf(pa, pa)); var rev = makeRevocable({}, {}); revokeProxy(rev); print(T(function () { return Reflect.ownKeys(rev); })); print(Error.isError(makeProxy(new Error('p'), {})));",
    // Post-trap invariant error texts (get, set, has, deleteProperty, getOwnPropertyDescriptor, defineProperty, ownKeys, proto, extensibility, construct, bad trap).
    r"var t = Object.defineProperties({}, {ro: {value: 1, writable: false, configurable: false}, noGet: {set: function () {}, configurable: false}, noSet: {get: function () { return 1; }, configurable: false}, ncw: {value: 1, writable: true, configurable: false}}); var ne = Object.preventExtensions({a: 1}); print(T(function () { return makeProxy(t, {get: function () { return 2; }}).ro; })); print(T(function () { return makeProxy(t, {get: function () { return 2; }}).noGet; })); print(T(function () { return Reflect.set(makeProxy(t, {set: function () { return true; }}), 'ro', 2); })); print(T(function () { return Reflect.set(makeProxy(t, {set: function () { return true; }}), 'noSet', 2); })); print(T(function () { return 'ro' in makeProxy(t, {has: function () { return false; }}); })); print(T(function () { return 'a' in makeProxy(ne, {has: function () { return false; }}); })); print(T(function () { return Reflect.deleteProperty(makeProxy(t, {deleteProperty: function () { return true; }}), 'ro'); })); print(T(function () { return Reflect.deleteProperty(makeProxy(ne, {deleteProperty: function () { return true; }}), 'a'); })); print(T(function () { return Object.getOwnPropertyDescriptor(makeProxy(t, {getOwnPropertyDescriptor: function () { return 5; }}), 'a'); })); print(T(function () { return Object.getOwnPropertyDescriptor(makeProxy(t, {getOwnPropertyDescriptor: function () { return undefined; }}), 'ro'); })); print(T(function () { return Object.getOwnPropertyDescriptor(makeProxy(ne, {getOwnPropertyDescriptor: function () { return undefined; }}), 'a'); })); print(T(function () { return Object.getOwnPropertyDescriptor(makeProxy(t, {getOwnPropertyDescriptor: function () { return {value: 2, writable: false, configurable: false}; }}), 'ro'); })); print(T(function () { return Object.getOwnPropertyDescriptor(makeProxy(t, {getOwnPropertyDescriptor: function () { return {value: 1, configurable: false}; }}), 'z'); })); print(T(function () { return Object.getOwnPropertyDescriptor(makeProxy(t, {getOwnPropertyDescriptor: function () { return {value: 1, writable: false, configurable: false}; }}), 'ncw'); }));",
    r"var t = Object.defineProperties({}, {ro: {value: 1, writable: false, configurable: false}, ncw: {value: 1, writable: true, configurable: false}}); var ne = Object.preventExtensions({a: 1}); print(T(function () { return Object.defineProperty(makeProxy(ne, {defineProperty: function () { return true; }}), 'b', {value: 1}); })); print(T(function () { return Object.defineProperty(makeProxy(t, {defineProperty: function () { return true; }}), 'b', {value: 1, configurable: false}); })); print(T(function () { return Object.defineProperty(makeProxy(t, {defineProperty: function () { return true; }}), 'ro', {value: 2}); })); print(T(function () { return Object.defineProperty(makeProxy(t, {defineProperty: function () { return true; }}), 'ncw', {writable: false}); })); print(T(function () { return Reflect.ownKeys(makeProxy({}, {ownKeys: function () { return 5; }})); })); print(T(function () { return Reflect.ownKeys(makeProxy({}, {ownKeys: function () { return [1]; }})); })); print(T(function () { return Reflect.ownKeys(makeProxy({}, {ownKeys: function () { return ['a', 'a']; }})); })); print(T(function () { return Reflect.ownKeys(makeProxy(t, {ownKeys: function () { return []; }})); })); print(T(function () { return Reflect.ownKeys(makeProxy(ne, {ownKeys: function () { return []; }})); })); print(T(function () { return Reflect.ownKeys(makeProxy(ne, {ownKeys: function () { return ['a', 'b']; }})); })); print(T(function () { return Object.getPrototypeOf(makeProxy({}, {getPrototypeOf: function () { return 5; }})); })); print(T(function () { return Object.getPrototypeOf(makeProxy(ne, {getPrototypeOf: function () { return null; }})); })); print(T(function () { return Object.setPrototypeOf(makeProxy(ne, {setPrototypeOf: function () { return true; }}), null); })); print(T(function () { return Object.isExtensible(makeProxy({}, {isExtensible: function () { return false; }})); })); print(T(function () { return Object.preventExtensions(makeProxy({}, {preventExtensions: function () { return true; }})); })); print(T(function () { return new (makeProxy(function () {}, {construct: function () { return 5; }}))(); })); var pb = makeProxy(function () {}, {get: 1, apply: 1, construct: 1}); print(T(function () { return pb.a; }), N(function () { pb(); }), N(function () { new pb(); }));",
    // Rule 1: error message formatting fires zero traps; prototype-chain proxy get/set/has; Error cause proxy.
    r"var fired = []; var spy = makeProxy({}, {get: function (o, k) { fired.push(k); return o[k]; }}); var pObj = makeProxy({}, spy), pArr = makeProxy([], spy), pNull = makeProxy(Object.create(null), spy), pRev = makeRevocable({}, spy); revokeProxy(pRev); print(T(function () { return Object.defineProperty({}, 'a', {get: pObj}); })); print(T(function () { return Object.defineProperty({}, 'a', {get: pArr}); })); print(T(function () { return Object.defineProperty({}, 'a', {get: pNull}); })); print(T(function () { return Object.defineProperty({}, 'a', {get: pRev}); })); print('fired:', fired.length); var P = {__proto__: makeProxy({}, {get: function (o, k) { return 'got ' + String(k); }, set: function (o, k, v) { print('set', String(k), v); return true; }, has: function (o, k) { print('has', String(k)); return true; }})}; print(Reflect.get(P, 'x'), Reflect.set(P, 'x', 1), Reflect.has(P, 'x'), JSON.stringify(Object.keys(P))); var e = new Error('m', makeProxy({cause: 1}, {has: function (o, k) { print('has', k); return k in o; }, get: function (o, k) { print('get', k); return o[k]; }})); print(e.cause);",
];

const GLOBAL_HELP: &str = "function T(f) { try { var v = f(); return typeof v === 'string' ? JSON.stringify(v) : String(v); } catch (e) { return e.name + ': ' + e.message; } }
function N(f) { try { f(); return 'ok'; } catch (e) { return e.name; } }
function D(o, k) { var d = Object.getOwnPropertyDescriptor(o, k); return d ? [d.writable, d.enumerable, d.configurable].map(Number).join('') : 'none'; }
";

const PROXY_GLOBAL: &[&str] = &[
    // 1. Proxy & Proxy.revocable shape, descriptors, constructor/non-constructor rules, and all 13 revoked traps.
    r#"print(typeof Proxy, 'prototype' in Proxy, Reflect.ownKeys(Proxy).join(), Object.getPrototypeOf(Proxy) === Function.prototype);
print(Proxy.length, D(Proxy, 'length'), JSON.stringify(Proxy.name), D(Proxy, 'name'), Proxy.revocable.length, JSON.stringify(Proxy.revocable.name), D(Proxy, 'revocable'), D(globalThis, 'Proxy'));
print(T(function () { return Proxy({}, {}); }));
print(T(function () { return new Proxy(1, {}); }), T(function () { return new Proxy({}, null); }), T(function () { return Proxy.revocable(null, {}); }));
print(N(function () { new Proxy.revocable({}, {}); }));
var r = Proxy.revocable({a: 1}, {});
print(Reflect.ownKeys(r).join(), D(r, 'proxy'), D(r, 'revoke'), r.revoke.length, JSON.stringify(r.revoke.name), N(function () { new r.revoke(); }));
print(r.proxy.a, r.revoke(), r.revoke());
print(T(function () { return r.proxy.a; }));
print(T(function () { r.proxy.a = 2; }));
print(T(function () { return 'a' in r.proxy; }));
print(T(function () { return delete r.proxy.a; }));
print(T(function () { return Object.keys(r.proxy); }));
print(T(function () { return Object.getPrototypeOf(r.proxy); }));
print(T(function () { return Object.setPrototypeOf(r.proxy, null); }));
print(T(function () { return Object.isExtensible(r.proxy); }));
print(T(function () { return Object.preventExtensions(r.proxy); }));
print(T(function () { return Object.defineProperty(r.proxy, 'a', {value: 1}); }));
print(T(function () { return Object.getOwnPropertyDescriptor(r.proxy, 'a'); }));
var rf = Proxy.revocable(function f(x) { return x; }, {});
print(rf.proxy(7), typeof new rf.proxy());
rf.revoke();
print(T(function () { return rf.proxy(7); }), T(function () { return new rf.proxy(); }), Function.prototype.toString.call(rf.proxy));"#,
    // 2. Array + Proxy: Array.isArray, concat, flat, species, Array.from, mutators.
    r#"var rev = Proxy.revocable([], {}); rev.revoke();
print(Array.isArray(new Proxy([], {})), Array.isArray(new Proxy(new Proxy([], {}), {})), Array.isArray(new Proxy({}, {})));
print(T(function () { return Array.isArray(rev.proxy); }));
print(JSON.stringify([1].concat(new Proxy([2, 3], {}))));
print(JSON.stringify([1].concat(new Proxy([2, 3], {get: function (t, k, r) { return k === Symbol.isConcatSpreadable ? false : Reflect.get(t, k, r); }}))).length > 0);
print(T(function () { return [].concat(rev.proxy); }));
print(T(function () { return Array.prototype.concat.call(rev.proxy, 1); }));
print(JSON.stringify([1, new Proxy([2, new Proxy([3], {})], {})].flat(2)));
print(T(function () { return [rev.proxy].flat(); }));
var a = [10, 20];
var C = new Proxy(function () { return []; }, {construct: function (t, args) { var out = []; out.tag = args[0]; return out; }});
a.constructor = new Proxy({}, {get: function (t, k) { if (k === Symbol.species) return C; }});
var sl = a.slice(0);
print(sl.join(), sl.tag);
var ops = [];
var pa = new Proxy([3, 1, 2], {get: function (t, k, r) { ops.push('g:' + String(k)); return Reflect.get(t, k, r); }, set: function (t, k, v, r) { ops.push('s:' + String(k)); return Reflect.set(t, k, v, r); }});
pa.push(4);
print(pa.pop(), pa.join('-'), ops.join(','));
print(JSON.stringify(Array.from(new Proxy({length: 2, 0: 'a', 1: 'b'}, {}))));"#,
    // 3. JSON + Proxy: plain-path bailout (getter, callable with toJSON, proxy prototype with toJSON and array hole), circular proxies, revoked proxies.
    r#"print(JSON.stringify(new Proxy({a: 1}, {get: function (t, k) { return k === 'a' ? 99 : t[k]; }})));
print(JSON.stringify(new Proxy(function () {}, {get: function (t, k) { if (k === 'toJSON') return function () { return 42; }; }})));
var o = Object.create(new Proxy({}, {get: function (t, k) { if (k === 'toJSON') return function () { return 'proto'; }; }}));
print(JSON.stringify(o));
var a = [, 2];
Object.setPrototypeOf(a, new Proxy(Array.prototype, {get: function (t, k, r) { return k === '0' ? 10 : Reflect.get(t, k, r); }}));
print(JSON.stringify(a));
var q = new Proxy({}, {}); q.a = q;
print(T(function () { return JSON.stringify(q); }));
var l = new Proxy([], {}); l[0] = l;
print(T(function () { return JSON.stringify(l); }));
var rev = Proxy.revocable([], {}); rev.revoke();
print(T(function () { return JSON.stringify(rev.proxy); }));
print(T(function () { return JSON.stringify({}, rev.proxy); }));"#,
    // 4. Object.prototype.toString, Function.prototype.toString, Error.captureStackTrace/stack, Iterator.from, isPrototypeOf.
    r#"var rev = Proxy.revocable([], {}); rev.revoke();
print(Object.prototype.toString.call(new Proxy([], {})), Object.prototype.toString.call(new Proxy({}, {})), Object.prototype.toString.call(new Proxy(function () {}, {})));
print(Object.prototype.toString.call(new Proxy([], {get: function (t, k) { return k === Symbol.toStringTag ? 'MyTag' : t[k]; }})));
print(T(function () { return Object.prototype.toString.call(rev.proxy); }));
print(Function.prototype.toString.call(new Proxy(function f() {}, {})), T(function () { return Function.prototype.toString.call(new Proxy({}, {})); }));
var fired = [];
var spy = new Proxy({}, {get: function (t, k) { fired.push('g:' + String(k)); }, defineProperty: function () { fired.push('d'); return true; }, isExtensible: function () { fired.push('e'); return true; }});
print(T(function () { Error.captureStackTrace(spy); }), 'fired:' + fired.join());
var err = new Error('boom');
var efired = [];
var perr = new Proxy(err, {get: function (t, k, r) { efired.push('g:' + String(k)); return Reflect.get(t, k, r); }, getPrototypeOf: function (t) { efired.push('p'); return Reflect.getPrototypeOf(t); }});
print(typeof perr.stack, 'efired:' + efired.join());
efired = [];
var perr2 = Object.create(new Proxy(err, {getPrototypeOf: function () { efired.push('p'); return err; }}));
print(typeof Object.getOwnPropertyDescriptor(err, 'stack').get.call(perr2), 'efired2:' + efired.join());
var selfP = new Proxy({next: function () { return {done: true}; }}, {getPrototypeOf: function () { return selfP; }});
print(T(function () { return Object.prototype.isPrototypeOf.call({}, selfP); }));
print(T(function () { return Iterator.from(selfP); }));
var iterP = new Proxy({next: function () { return {done: true}; }}, {getPrototypeOf: function () { return Iterator.prototype; }});
print(Iterator.from(iterP) === iterP);"#,
];

#[test]
fn proxy_object_and_reflect_answer_as_chrome() {
    let programs = OBJECT_REFLECT.iter().map(|p| format!("{HELP}{p}")).collect();
    as_chrome("PROXY_OBJECT_REFLECT", programs);
}

#[test]
fn proxy_global_array_json_and_misc_answer_as_chrome() {
    let programs = PROXY_GLOBAL.iter().map(|p| format!("{GLOBAL_HELP}{p}")).collect();
    as_chrome("PROXY_GLOBAL", programs);
}

/// Rule 2: every kept built-in marker and the global object's names still stop through a trap-free proxy.
#[test]
fn proxy_rule2_markers_and_global_still_stop() {
    let must_halt = [
        // Global absent built-ins through a trap-free proxy: read, descriptor, define, assign.
        "new Proxy(globalThis, {}).Temporal;",
        "new Proxy(globalThis, {}).WebAssembly;",
        "Object.getOwnPropertyDescriptor(new Proxy(globalThis, {}), 'Temporal');",
        "Object.defineProperty(new Proxy(globalThis, {}), 'Temporal', {value: 1});",
        "Reflect.defineProperty(new Proxy(globalThis, {}), 'Temporal', {value: 1});",
        "new Proxy(globalThis, {}).Temporal = 1;",
        // Nested trap-free proxy around globalThis.
        "Object.defineProperty(new Proxy(new Proxy(globalThis, {}), {}), 'Temporal', {value: 1});",
        // Global object ownKeys: without trap and with ownKeys trap.
        "Object.keys(new Proxy(globalThis, {}));",
        "Object.getOwnPropertyNames(new Proxy(globalThis, {}));",
        "Reflect.ownKeys(new Proxy(globalThis, {}));",
        "Reflect.ownKeys(new Proxy(globalThis, {ownKeys: function () { return ['a']; }}));",
        // Kept built-in absent markers through trap-free proxies.
        "new Proxy(Array, {}).fromAsync;",
        "Object.defineProperty(new Proxy(Array, {}), 'fromAsync', {value: 1});",
        "new Proxy(Date.prototype, {}).toLocaleString;",
        "Object.getOwnPropertyDescriptor(new Proxy(Date.prototype, {}), 'toLocaleString');",
        "new Proxy(Date.prototype, {}).toTemporalInstant;",
        "new Proxy(DataView.prototype, {}).getBigInt64;",
        "new Proxy(console, {}).memory;",
        "new Proxy(Intl, {}).DateTimeFormat;",
        "new Proxy(Intl.Locale.prototype, {}).getCalendars;",
    ];
    on_script_thread(move || {
        for source in must_halt {
            for stress in [0, 1] {
                let res = SgEngine::with_stress(stress).try_run(source);
                assert!(res.is_err(), "expected unsupported stop (stress {stress}) for: {source}, got: {res:?}");
            }
        }
    });
}

#[test]
fn relative_time_constructor_through_proxy() {
    as_chrome("PROXY_RELATIVE_TIME", vec![include_str!("../chrome148/PROXY_RELATIVE_TIME.js").to_owned()]);
}
