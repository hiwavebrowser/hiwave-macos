//! Proxy Step 3: `Object` and `Reflect` trap orders, Rules 1–3, Chrome 148 error texts,
//! and verification that every kept built-in marker still stops through a trap-free proxy.
//! Global `Proxy` stays unbuilt until Step 4; tests install `makeProxy`/`makeRevocable`/`revokeProxy`.
use super::*;
use sg_vm::{Args, Halt, Local, Scope, Store};

fn with_proxy_helpers(stress: u32) -> SgEngine {
    let mut engine = SgEngine::with_stress(stress);
    fn make_proxy<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Result<Local<'s>, Halt> {
        cx.new_proxy(args.get(0), args.get(1))
    }
    fn revoke_proxy<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Result<Local<'s>, Halt> {
        cx.revoke_proxy(args.get(0));
        Ok(cx.undefined())
    }
    engine.add_function("makeProxy", 2, make_proxy);
    engine.add_function("makeRevocable", 2, make_proxy);
    engine.add_function("revokeProxy", 1, revoke_proxy);
    engine
}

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

#[test]
fn proxy_object_and_reflect_answer_as_chrome() {
    let programs = OBJECT_REFLECT.iter().map(|p| format!("{HELP}{p}")).collect();
    as_chrome_in("PROXY_OBJECT_REFLECT", programs, with_proxy_helpers);
}

/// Rule 2: every kept built-in marker and the global object's names still stop through a trap-free proxy,
/// and global `Proxy` stays unbuilt until Step 4.
#[test]
fn proxy_rule2_markers_and_global_still_stop() {
    let must_halt = [
        // Global Proxy itself is still unbuilt until Step 4.
        "typeof Proxy;",
        // Global absent built-ins through a trap-free proxy: read, descriptor, define, assign.
        "makeProxy(globalThis, {}).Temporal;",
        "makeProxy(globalThis, {}).WebAssembly;",
        "makeProxy(globalThis, {}).Proxy;",
        "Object.getOwnPropertyDescriptor(makeProxy(globalThis, {}), 'Temporal');",
        "Object.defineProperty(makeProxy(globalThis, {}), 'Temporal', {value: 1});",
        "Reflect.defineProperty(makeProxy(globalThis, {}), 'Temporal', {value: 1});",
        "makeProxy(globalThis, {}).Temporal = 1;",
        // Nested trap-free proxy around globalThis.
        "Object.defineProperty(makeProxy(makeProxy(globalThis, {}), {}), 'Temporal', {value: 1});",
        // Global object ownKeys: without trap and with ownKeys trap.
        "Object.keys(makeProxy(globalThis, {}));",
        "Object.getOwnPropertyNames(makeProxy(globalThis, {}));",
        "Reflect.ownKeys(makeProxy(globalThis, {}));",
        "Reflect.ownKeys(makeProxy(globalThis, {ownKeys: function () { return ['a']; }}));",
        // Kept built-in absent markers through trap-free proxies.
        "makeProxy(Array, {}).fromAsync;",
        "Object.defineProperty(makeProxy(Array, {}), 'fromAsync', {value: 1});",
        "makeProxy(Date.prototype, {}).toLocaleString;",
        "Object.getOwnPropertyDescriptor(makeProxy(Date.prototype, {}), 'toLocaleString');",
        "makeProxy(Date.prototype, {}).toTemporalInstant;",
        "makeProxy(DataView.prototype, {}).getBigInt64;",
        "makeProxy(console, {}).memory;",
        "makeProxy(Intl, {}).DateTimeFormat;",
        "makeProxy(Intl.Locale.prototype, {}).getCalendars;",
    ];
    on_script_thread(move || {
        for source in must_halt {
            for stress in [0, 1] {
                let res = with_proxy_helpers(stress).try_run(source);
                assert!(res.is_err(), "expected unsupported stop (stress {stress}) for: {source}, got: {res:?}");
            }
        }
    });
}

#[test]
fn relative_time_constructor_through_proxy() {
    let source = include_str!("../chrome148/PROXY_RELATIVE_TIME.js").to_owned();
    as_chrome_in("PROXY_RELATIVE_TIME", vec![source], with_proxy_helpers);
}
