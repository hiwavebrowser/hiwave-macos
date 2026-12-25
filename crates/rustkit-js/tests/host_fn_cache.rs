//! IDLE-GROWTH follow-up (#1803 R2): the cache of compiled host scripts is capped per realm. When a
//! run of one-off bodies fills it, the bodies the engine runs on every turn must stay compiled: the
//! cache drops the least recently used body, not all of them.

use rustkit_js::JsRuntime;

#[test]
fn a_body_run_every_turn_stays_compiled_while_one_off_bodies_fill_the_cache() {
    let mut rt = JsRuntime::new().unwrap();
    let fixed = "return typeof __rk;";
    rt.evaluate_host_turn(fixed, &[]).unwrap();
    let start = rt.host_script_compiles();
    for i in 0..1000 {
        rt.evaluate_host_turn(&format!("return {i};"), &[]).unwrap();
        rt.evaluate_host_turn(fixed, &[]).unwrap();
    }
    // One compile per one-off body; none for the fixed one.
    assert_eq!(
        rt.host_script_compiles() - start,
        1000,
        "the fixed body was compiled again"
    );
}

#[test]
fn a_cached_body_is_not_compiled_again() {
    let mut rt = JsRuntime::new().unwrap();
    for _ in 0..10 {
        rt.evaluate_host_turn("return 1;", &[]).unwrap();
        rt.evaluate_host_bookkeeping("return 2;").unwrap();
    }
    assert_eq!(rt.host_script_compiles(), 2);
}

/// #1803 R1 nit: the cache is keyed by realm. The same body run in two realms is compiled once in
/// each and never shares a function: each copy sees its own realm's global.
#[test]
fn the_same_body_in_two_realms_compiles_twice_and_sees_its_own_global() {
    use rustkit_js::JsValue;
    let mut rt = JsRuntime::new().unwrap();
    let body = "return String(globalThis.__mark);";
    rt.evaluate_script("globalThis.__mark = 'outer';").unwrap();
    let inner = rt.create_realm().unwrap();
    let outer = rt.enter_realm(inner);
    rt.evaluate_script("globalThis.__mark = 'inner';").unwrap();
    rt.enter_realm(outer);
    let start = rt.host_script_compiles();
    let mut seen = Vec::new();
    for _ in 0..3 {
        for realm in [outer, inner] {
            let back = rt.enter_realm(realm);
            seen.push(match rt.evaluate_host_turn(body, &[]).unwrap() {
                JsValue::String(v) => v,
                other => panic!("{other:?}"),
            });
            rt.enter_realm(back);
        }
    }
    assert_eq!(seen, ["outer", "inner", "outer", "inner", "outer", "inner"]);
    assert_eq!(rt.host_script_compiles() - start, 2, "once per realm, then cached in each");
}
