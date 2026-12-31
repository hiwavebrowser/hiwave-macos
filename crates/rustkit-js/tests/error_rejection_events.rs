//! Shared contract tests for error and promise rejection events (`P0-3`),
//! runnable on both Boa and SG backends.

use rustkit_js::{JsRuntime, JsValue};

fn eval_str(rt: &mut JsRuntime, source: &str) -> String {
    match rt.evaluate_script(source).expect("script should succeed") {
        JsValue::String(s) => s,
        other => panic!("expected string, got {other:?}"),
    }
}

fn install_hooks(rt: &mut JsRuntime) {
    rt.evaluate_with_host(
        r#"
        globalThis.__errors = [];
        globalThis.__rejections = [];
        globalThis.__wakes = 0;
        globalThis.__cancelError = false;
        globalThis.__cancelRejection = false;
        globalThis.__report = function(e, forPage) { __rk.reportError(e, forPage); };
        globalThis.__unsupported = function(i, m) { __rk.unsupported(i, m); };
        globalThis.__runDoc = function(src) { return __rk.runDocumentScript(src); };
        __rk.fireError = function(value, msg, file, line, col) {
            globalThis.__errors.push([String(value), msg, file, line, col].join("|"));
            return !globalThis.__cancelError;
        };
        __rk.fireRejection = function(type, promise, reason) {
            globalThis.__rejections.push(type + ":" + String(reason));
            return !globalThis.__cancelRejection;
        };
        __rk.wakeSoon = function() {
            globalThis.__wakes++;
        };
        "#,
    )
    .unwrap();
}

#[test]
fn script_errors_honor_registration_muted_unknown_and_cancel() {
    let mut rt = JsRuntime::new().unwrap();
    install_hooks(&mut rt);
    rt.set_document_url("https://example.test/page.html");
    rt.set_error_events(true);
    rt.set_error_reports(true, true);

    rt.register_script("same", "https://example.test/app.js", false);
    rt.register_script("cross", "https://cdn.other.test/lib.js", true);

    assert!(rt.evaluate_script_named("throw new Error('boom');", "same").is_err());
    assert!(rt.evaluate_script_named("throw new Error('secret');", "cross").is_err());
    assert!(rt.evaluate_script_named("throw new Error('anon');", "unregistered").is_err());

    let log = eval_str(&mut rt, "JSON.stringify(__errors)");
    assert!(log.contains("Error: boom|Uncaught Error: boom|https://example.test/app.js|"), "same-origin error: {log}");
    assert!(log.contains("null|Script error.||0|0"), "muted/unknown error must withhold details: {log}");
    assert_eq!(eval_str(&mut rt, "String(__errors.length)"), "3");

    let reports = rt.take_error_reports();
    assert_eq!(reports.len(), 3);
    assert!(reports.iter().all(|r| !r.canceled));

    // Canceled event sets `canceled: true` in error reports.
    rt.evaluate_script("__cancelError = true;").unwrap();
    assert!(rt.evaluate_script_named("throw new TypeError('caught-by-listener');", "same").is_err());
    let reports = rt.take_error_reports();
    assert_eq!(reports.len(), 1);
    assert!(reports[0].canceled);
}

#[test]
fn reported_errors_and_unsupported_records() {
    let mut rt = JsRuntime::new().unwrap();
    install_hooks(&mut rt);
    rt.set_document_url("https://example.test/doc.html");
    rt.set_error_events(true);
    rt.set_error_reports(true, true);
    rt.register_script("s1", "https://example.test/s1.js", false);

    // Document script throwing, caught by wrapper and handed to `__rk.reportError(e)`.
    rt.evaluate_script("try { __runDoc('throw new RangeError(\"bad\")'); } catch (e) { __report(e); }").unwrap();
    assert_eq!(eval_str(&mut rt, "String(__errors.length)"), "1");
    let first = eval_str(&mut rt, "__errors[0]");
    assert!(first.contains("Uncaught RangeError: bad|https://example.test/doc.html|"), "got {first}");
    let texts = rt.take_reported_errors();
    assert_eq!(texts, vec!["RangeError: bad".to_string()]);

    // `forThePage = true` (window.reportError) uses caller's script origin.
    rt.evaluate_script_named("__report(new Error('manual'), true);", "s1").unwrap();
    assert_eq!(eval_str(&mut rt, "String(__errors.length)"), "2");
    let second = eval_str(&mut rt, "__errors[1]");
    assert!(second.contains("Uncaught Error: manual|https://example.test/s1.js|"), "got {second}");

    // `unsupported` records unique (interface, member) with counts.
    rt.evaluate_script("__unsupported('Foo', 'bar'); __unsupported('Foo', 'bar');").unwrap();
    let unsup = rt.take_unsupported();
    assert_eq!(unsup.len(), 1);
    assert_eq!(unsup[0].0, "Foo");
    assert_eq!(unsup[0].1, "bar");
    assert_eq!(unsup[0].2, 2);
}

#[test]
fn rejection_events_lifecycle_cross_realm_and_rounds() {
    let mut rt = JsRuntime::new().unwrap();
    install_hooks(&mut rt);
    rt.set_rejection_events(true);
    rt.set_error_reports(true, true);

    // Same-turn catch suppresses unhandledrejection; unhandled fires once; late catch fires rejectionhandled.
    rt.evaluate_document_script(
        "Promise.reject('handled-now').catch(function(){}); var p = Promise.reject('left-1');",
    )
    .unwrap();
    assert_eq!(eval_str(&mut rt, "__rejections.join(',')"), "unhandledrejection:left-1");

    rt.evaluate_document_script("p.catch(function(){});").unwrap();
    assert_eq!(
        eval_str(&mut rt, "__rejections.join(',')"),
        "unhandledrejection:left-1,rejectionhandled:left-1"
    );

    let reports = rt.take_error_reports();
    assert_eq!(reports.len(), 1);
    assert!(reports[0].rejection);
    assert!(!reports[0].canceled);

    // Cross-realm: rejection in child realm dispatches to child realm's fireRejection.
    let child = rt.create_realm().unwrap();
    let main = rt.enter_realm(child);
    install_hooks(&mut rt);
    rt.evaluate_document_script("Promise.reject('child-r');").unwrap();
    assert_eq!(eval_str(&mut rt, "__rejections.join(',')"), "unhandledrejection:child-r");
    rt.enter_realm(main);
    assert_eq!(
        eval_str(&mut rt, "__rejections.join(',')"),
        "unhandledrejection:left-1,rejectionhandled:left-1"
    );

    // Dropping child realm leaves main realm clean.
    rt.drop_realm(child);

    // Bounded rounds + wakeSoon when a page listener keeps rejecting.
    rt.evaluate_document_script(
        r#"
        globalThis.__chain = 0;
        globalThis.__pageRejectionListener = function(type) {
            if (type === 'unhandledrejection' && globalThis.__chain < 25) {
                globalThis.__chain++;
                Promise.reject('chain-' + globalThis.__chain);
            }
        };
        "#,
    )
    .unwrap();
    rt.evaluate_with_host(
        r#"
        __rk.fireRejection = function(type, p, reason) {
            globalThis.__pageRejectionListener(type, p, reason);
            return true;
        };
        "#,
    )
    .unwrap();
    rt.evaluate_document_script("Promise.reject('chain-0');").unwrap();
    assert!(
        eval_str(&mut rt, "String(__wakes > 0)") == "true",
        "expected wakeSoon when rejection rounds exceed limit"
    );
    // Subsequent turns drain the remaining chain.
    rt.run_jobs().unwrap();
    assert_eq!(eval_str(&mut rt, "String(__chain)"), "25");
}

/// The `error` event of `reportError` has the page's place, whichever of the page's and the embedder's functions are
/// compiled by then: each source reports once in every turn, from its line 3.
#[test]
fn a_reported_error_has_the_page_s_place_in_compiled_code() {
    const TURNS: usize = 20;
    const COMPILED: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));
    // The turns looked at: all of them, or those in which the page's function is compiled.
    let all = 0..TURNS;
    let compiled = if COMPILED { 10..TURNS } else { 0..0 };
    let cases = [
        ("a call at the top level", all.clone(), "\nfor (var i = 0; i < 20; i++)\n  { turn(i); __report(new Error('m'), true); }"),
        ("a call in a function", all.clone(), "function f() {\n\n  __report(new Error('m'), true); }\nfor (var i = 0; i < 20; i++) { turn(i); f(); }"),
        ("a call by a caller", all.clone(), "function g() {\n\n  __report(new Error('m'), true); }\nfunction f() { g(); }\nfor (var i = 0; i < 20; i++) { turn(i); f(); }"),
        ("a getter", all.clone(), "var o = Object.defineProperty({}, 'x', { get: __it });\nfunction f() {\n  return o.x; }\nfor (var i = 0; i < 20; i++) { turn(i); f(); }"),
        ("a callback", all, "function f() {\n\n  [1].forEach(__it); }\nfor (var i = 0; i < 20; i++) { turn(i); f(); }"),
        ("a spread call", compiled.clone(), "function f() {\n\n  __report(...[new Error('m'), true]); }\nfor (var i = 0; i < 20; i++) { turn(i); f(); }"),
        ("a conversion", compiled.clone(), "var o = { valueOf: __it };\nfunction f() {\n  return +o; }\nfor (var i = 0; i < 20; i++) { turn(i); f(); }"),
        ("instanceof", compiled.clone(), "var o = { [Symbol.hasInstance]: __it };\nfunction f() {\n  return 1 instanceof o; }\nfor (var i = 0; i < 20; i++) { turn(i); f(); }"),
        ("an iterator", compiled, "var o = { [Symbol.iterator]: __iterator };\nfunction f() {\n  for (var x of o); }\nfor (var i = 0; i < 20; i++) { turn(i); f(); }"),
    ];
    for (name, turns, source) in cases {
        let mut rt = JsRuntime::new().unwrap();
        install_hooks(&mut rt);
        rt.evaluate_with_host(
            "globalThis.__places = []; globalThis.turn = function(i) { __places[i] = 'none'; };
             globalThis.__it = function() { __rk.reportError(new Error('m'), true); return 1; };
             globalThis.__iterator = function() { __it(); return { next() { return { done: true }; } }; };
             __rk.fireError = function(value, msg, file, line) { __places[__places.length - 1] = file + ':' + line; return true; };",
        )
        .unwrap();
        rt.set_error_events(true);
        rt.set_error_reports(true, true);
        rt.register_script("s1", "https://example.test/s1.js", false);
        rt.evaluate_script_named(source, "s1").unwrap();
        let places = eval_str(&mut rt, "__places.join(' ')");
        let places: Vec<&str> = places.split(' ').collect();
        assert_eq!(places.len(), TURNS, "{name}");
        assert!(places[turns].iter().all(|place| *place == "https://example.test/s1.js:3"), "{name}: {places:?}");
    }
}
