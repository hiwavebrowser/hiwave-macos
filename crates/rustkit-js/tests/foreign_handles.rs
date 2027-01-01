//! What a runtime gives out names it: another runtime on the same thread refuses it, and does not take it for
//! something of its own at the same place.

use rustkit_js::{JsRuntime, JsValue, ModuleState};

fn runtime(tag: &str) -> JsRuntime {
    let mut rt = JsRuntime::new().unwrap();
    rt.evaluate_script(&format!("var tag = '{tag}'; function f() {{ return tag; }}")).unwrap();
    rt
}

fn tag(rt: &mut JsRuntime) -> String {
    match rt.evaluate_script("tag") {
        Ok(JsValue::String(s)) => s,
        other => panic!("{other:?}"),
    }
}

#[test]
fn nothing_runs_in_a_realm_of_another_runtime() {
    let (mut a, mut b) = (runtime("a"), runtime("b"));
    // A second realm in each, so that the numbers agree.
    let (of_a, of_b) = (a.create_realm().unwrap(), b.create_realm().unwrap());
    assert_ne!(of_a, of_b);
    assert_ne!(a.main_realm(), b.main_realm());
    for foreign in [of_a, a.main_realm()] {
        let own = b.enter_realm(foreign);
        assert_eq!(own, b.main_realm());
        assert!(b.evaluate_script("globalThis.tag = 'changed'").is_err());
        assert!(b.evaluate_with_host("return 1;").is_err());
        assert!(b.keep_function("(function () {})").is_err());
        assert!(b.begin_module("https://b.test/m.js", "export {}").is_err());
        assert_eq!(b.enter_realm(own), foreign);
        assert_eq!(tag(&mut b), "b");
    }
    assert_eq!(tag(&mut a), "a");
}

#[test]
fn a_realm_of_another_runtime_is_not_exposed_dropped_or_given_an_origin() {
    let (mut a, mut b) = (runtime("a"), runtime("b"));
    let (of_a, of_b) = (a.create_realm().unwrap(), b.create_realm().unwrap());
    let main = b.main_realm();
    assert!(b.expose_realm_global(main, "other", of_a).is_err());
    assert!(b.expose_realm_global(a.main_realm(), "other", of_b).is_err());
    assert!(matches!(b.evaluate_script("typeof other"), Ok(JsValue::String(s)) if s == "undefined"));
    assert!(!b.drop_realm(of_a));
    b.enter_realm(of_b);
    assert!(b.evaluate_script("1").is_ok(), "its own realm of that number is still there");
    b.enter_realm(main);

    b.set_blob_random(|n| Some(vec![7; n]));
    b.set_realm_origin(main, "https://b.test");
    b.set_realm_origin(a.main_realm(), "https://a.test");
    let url = match b.evaluate_with_host("return __rk.blobUrl(0)[0];") {
        Ok(JsValue::String(url)) => url,
        other => panic!("{other:?}"),
    };
    assert!(url.starts_with("blob:https://b.test/"), "{url}");
}

#[test]
fn a_kept_function_and_a_module_are_their_runtimes() {
    let (mut a, mut b) = (runtime("a"), runtime("b"));
    let (fa, fb) = (a.keep_function("f").unwrap(), b.keep_function("f").unwrap());
    assert!(b.call_kept(fa, &[]).is_err());
    assert!(matches!(b.call_kept(fb, &[]), Ok(JsValue::String(s)) if s == "b"));
    let url = "https://same.test/m.js";
    let (ma, mb) = (a.begin_module(url, "export {}").unwrap(), b.begin_module(url, "export {}").unwrap());
    assert!(matches!(b.poll_module(&ma), ModuleState::Failed(_)));
    assert!(!matches!(b.poll_module(&mb), ModuleState::Failed(_)));
}
