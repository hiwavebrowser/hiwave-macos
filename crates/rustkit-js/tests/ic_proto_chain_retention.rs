//! IC-PROTO-CHAIN retention (Atlas's rule from #1532/#1578): a cached deep read holds the receiver's
//! shape and the guarded chain's shapes WEAKLY, so a parent-realm read site that read a property
//! several prototypes up the chains of objects made in child realms keeps none of those realms
//! alive. Three child realms each hand the parent C1, the bottom of a chain C1 -> C2 -> H whose
//! holder H has `deepR` and whose top is the child's own `Object.prototype`; the parent's site
//! reads `deepR` from objects made from C1 (the guard covers C1, C2 and H; H's shape points at the
//! child's Object.prototype, the receiver's shape at C1). With the realms unreferenced, a
//! collection, more allocation and two collections: no child `Object.prototype` may be alive.
//! Boa's Context directly, so the test can ClearKeptObjects. Runs in `cargo test -p rustkit-js`.

use boa_engine::{Context, JsValue, Source, js_string, property::PropertyKey};

#[test]
fn a_cached_deep_read_keeps_no_realm_whose_chain_it_guarded() {
    let mut context = Context::default();
    let eval = |context: &mut Context, src: &str| context.eval(Source::from_bytes(src.as_bytes())).unwrap();
    eval(&mut context, "var read = function (o) { return o.deepR; }; var protos = [], got = 0;");
    for _ in 0..3 {
        let realm = context.create_realm().unwrap();
        let parent = context.enter_realm(realm);
        let object: JsValue = eval(
            &mut context,
            "var H = Object.create(Object.prototype); H.deepR = 1; var C2 = Object.create(H); C2.c2 = 1; \
             var C1 = Object.create(C2); C1.c1 = 1; C1",
        );
        drop(context.enter_realm(parent));
        let key = PropertyKey::from(js_string!("cur"));
        context.global_object().set(key, object, false, &mut context).unwrap();
        eval(
            &mut context,
            "var P = Object.getPrototypeOf(Object.getPrototypeOf(Object.getPrototypeOf(cur))); \
             for (var i = 0; i < 5; i++) got += read(Object.create(cur)); \
             protos.push(new WeakRef(P)); P = undefined; cur = undefined;",
        );
    }
    assert_eq!(eval(&mut context, "got").as_number(), Some(15.0), "the reads");
    context.clear_kept_objects();
    boa_gc::force_collect();
    eval(&mut context, "for (var j = 0; j < 300; j++) Object.create({});");
    context.clear_kept_objects();
    boa_gc::force_collect();
    boa_gc::force_collect();
    let live = eval(&mut context, "protos.filter(function (w) { return w.deref() !== undefined }).length");
    assert_eq!(live.as_number(), Some(0.0), "child Object.prototypes (and their realms) still alive: {live:?}");
}
