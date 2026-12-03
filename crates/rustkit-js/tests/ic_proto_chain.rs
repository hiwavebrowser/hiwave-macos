//! INLINE-CACHE (JS speed track S0-1), HIWAVE PATCH (ic-proto-chain): a property read found more
//! than one prototype level up (a method on a class two levels up the hierarchy) is cached with a
//! `ChainGuard` over the receiver's prototype chain, instead of walking [[Get]] on every read
//! (jit_plan.md: ~49x V8 Ignition on 2026-11-15, 41x on develop a6500714). The count that shows it
//! is the vm-stats `GetPropertyByName` miss counter, switched on for this process; the other tests
//! pin what the guard must still see. Runs in `cargo test -p rustkit-js` (CI and the batch).

use rustkit_js::{JsRuntime, JsValue};

fn s(rt: &mut JsRuntime, src: &str) -> String {
    match rt.evaluate_script(src).unwrap() {
        JsValue::String(s) => s,
        other => panic!("{src}: {other:?}"),
    }
}

/// The counter is per process; each test reads its own delta around a script that has only the
/// read site under test inside its loop.
#[test]
fn a_read_two_prototype_levels_up_hits_the_cache() {
    unsafe { std::env::set_var("RUSTKIT_VM_STATS", "1") };
    let mut rt = JsRuntime::new().unwrap();
    rt.evaluate_script(
        "class A { m() { return 'a' } } class B extends A {} class C extends B {}\
         var run = function (o, n) { var f; for (var i = 0; i < n; i++) f = o.m; return f };\
         run(new C(), 2);",
    )
    .unwrap();
    let before = rustkit_js::vm_stats_get_by_name_misses();
    let got = s(&mut rt, "String(run(new C(), 1000)())");
    let missed = rustkit_js::vm_stats_get_by_name_misses() - before;
    assert_eq!(got, "a");
    assert!(missed <= 3, "1000 reads two levels up missed the cache {missed} times");
}

/// What a held guard must still see after the site is warm: a shadowing property added below the
/// holder, the holder's own method replaced, the chain re-linked, a deleted method, and a getter
/// two levels up called with the receiver as `this`.
#[test]
fn a_cached_deep_read_sees_every_change_on_the_chain() {
    let mut rt = JsRuntime::new().unwrap();
    let got = s(
        &mut rt,
        "class A { m() { return 'a' } get g() { return this.tag } } class B extends A {} class C extends B {}\
         var read = function (o) { return o.m() };\
         var o = new C(); o.tag = 'me'; var out = [];\
         for (var i = 0; i < 5; i++) read(o);\
         out.push(read(o));\
         B.prototype.m = function () { return 'b' }; out.push(read(o));\
         delete B.prototype.m; out.push(read(o));\
         A.prototype.m = function () { return 'a2' }; out.push(read(o));\
         Object.setPrototypeOf(C.prototype, { m: function () { return 'z' } }); out.push(read(o));\
         var getg = function (x) { return x.g }; var p = new (class extends (class extends A {}) {})(); p.tag = 't';\
         for (var j = 0; j < 5; j++) getg(p);\
         out.push(getg(p));\
         out.join(',')",
    );
    assert_eq!(got, "a,b,a,a2,z,t");
}

/// A Proxy or a dictionary-mode object on the chain: the read still answers what [[Get]] answers.
#[test]
fn a_deep_read_through_a_proxy_or_a_dictionary_object_stays_right() {
    let mut rt = JsRuntime::new().unwrap();
    let got = s(
        &mut rt,
        "var calls = 0; var top = { m: 1 };\
         var mid = new Proxy(Object.create(top), { get: function (t, k, r) { calls++; return Reflect.get(t, k, r) } });\
         var low = Object.create(mid); var read = function (o) { return o.m };\
         for (var i = 0; i < 5; i++) read(low);\
         var dict = Object.create(top); for (var k = 0; k < 200; k++) dict['k' + k] = k; for (var k = 0; k < 200; k++) delete dict['k' + k];\
         var under = Object.create(Object.create(dict));\
         for (var i = 0; i < 5; i++) read(under);\
         top.m = 2; var a = read(under); dict.m = 3; var b = read(under);\
         [calls, a, b].join(',')",
    );
    assert_eq!(got, "5,2,3");
}
