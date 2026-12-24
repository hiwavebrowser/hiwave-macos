//! `JsRuntime::define_private_symbols`: a property under such a symbol reads and writes as any other for the
//! embedder's scripts, and no page can find it. Run by `cargo test -p rustkit-js --test private_symbols`.

use rustkit_js::{JsRuntime, JsValue};

fn run(body: &str) -> String {
    let mut rt = JsRuntime::new().unwrap();
    rt.define_private_symbols(&["mark"]).unwrap();
    match rt.evaluate_host_turn(&format!("var M = __rk.mark; {body}"), &[]).unwrap() {
        JsValue::String(s) => s,
        other => format!("{other:?}"),
    }
}

#[test]
fn it_is_a_property_of_its_holder_and_not_inherited() {
    assert_eq!(
        run("function read(o) { return o[M]; } var a = {}, b = {}; a[M] = 1; b[M] = 2; var c = Object.create(a), n = 0; \
             for (var i = 0; i < 100; i++) n += read(a) + read(b) + (read(c) === undefined ? 1 : 0); \
             a[M] = 5; return [n, read(a), read(c), M in c, (c[M] = 6, read(c)), delete a[M], read(a), M in a].join(' ');"),
        "400 5  false 6 true  false"
    );
}

#[test]
fn no_list_of_own_keys_has_it() {
    assert_eq!(
        run("var s = Symbol('s'); return [{}, [1], new String('ab'), new Uint8Array(1), function () {}].map(function (o) { \
               o[s] = 1; o[M] = 2; \
               return Object.getOwnPropertySymbols(o).length + ':' + Reflect.ownKeys(o).indexOf(M) + ':' + \
                 Object.getOwnPropertySymbols(Object.assign({}, o)).length + ':' + Object.getOwnPropertySymbols({ ...o }).length; }).join(' ');"),
        "1:-1:1:1 1:-1:1:1 1:-1:1:1 1:-1:1:1 1:-1:1:1"
    );
}

/// The object turns to a dictionary shape after many properties.
#[test]
fn a_large_object_does_not_list_it_either() {
    assert_eq!(
        run("var o = {}; o[M] = 1; for (var i = 0; i < 3000; i++) o['k' + i] = i; delete o.k7; \
             return [Object.getOwnPropertySymbols(o).length, Reflect.ownKeys(o).length, o[M]].join(' ');"),
        "0 2999 1"
    );
}

#[test]
fn a_proxy_has_none_and_traps_none() {
    assert_eq!(
        run("var t = {}, heard = 0; t[M] = 1; \
             var p = new Proxy(t, new Proxy({}, { get: function () { heard++; return undefined; } })), q = Object.create(p), w = Object.create(p); w[M] = 3; \
             var r = Proxy.revocable({}, {}); r.revoke(); \
             var set = Reflect.set(p, M, 9), def = Reflect.defineProperty(p, M, { value: 9 }); \
             return [p[M], q[M], r.proxy[M], M in p, M in q, set, def, Reflect.deleteProperty(p, M), \
                     Reflect.getOwnPropertyDescriptor(p, M), t[M], w[M], heard].join(' ');"),
        "   false false false false true  1 3 0"
    );
}

#[test]
fn freezing_leaves_it_writable() {
    assert_eq!(
        run("var o = { a: 1 }; o[M] = 1; Object.freeze(o); o[M] = 2; return [Object.isFrozen(o), o[M]].join(' ');"),
        "true 2"
    );
}
