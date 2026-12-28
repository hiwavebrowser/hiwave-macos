//! Integration tests for `JsRuntime` running on the Striped Gorilla (`--no-default-features --features sg`) backend.
#![cfg(feature = "sg")]

use rustkit_js::{JsRuntime, JsValue, LogLevel, RealmId};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

fn assert_num(actual: JsValue, expected: f64) {
    match actual {
        JsValue::Number(n) if (n - expected).abs() < f64::EPSILON => {}
        other => panic!("expected Number({expected}), got {other:?}"),
    }
}

fn assert_str(actual: JsValue, expected: &str) {
    match actual {
        JsValue::String(s) if s == expected => {}
        other => panic!("expected String({expected:?}), got {other:?}"),
    }
}

fn assert_bool(actual: JsValue, expected: bool) {
    match actual {
        JsValue::Boolean(b) if b == expected => {}
        other => panic!("expected Boolean({expected}), got {other:?}"),
    }
}

#[test]
fn basic_scripts_and_global_lexical_bindings() {
    let mut rt = JsRuntime::new().unwrap();
    assert_num(rt.evaluate_script("1 + 2").unwrap(), 3.0);
    assert_str(rt.evaluate_script("'hi' + '!'").unwrap(), "hi!");
    assert_bool(rt.evaluate_script("true && false").unwrap(), false);

    rt.set_global("answer", JsValue::Number(21.0)).unwrap();
    assert!(rt.has_global("answer"));
    assert_num(rt.evaluate_script("answer * 2").unwrap(), 42.0);

    // Top-level let/const/class persist across classic scripts in the same realm.
    rt.evaluate_script("let count = 10; const base = 5; class Box { constructor(v) { this.v = v; } }").unwrap();
    assert_num(rt.evaluate_script("count += base; new Box(count).v").unwrap(), 15.0);
    assert!(rt.evaluate_script("let count = 99;").is_err(), "redeclaring global let must fail");
    assert_num(rt.evaluate_script("count").unwrap(), 15.0);
}

#[test]
fn multi_realm_isolation_exposure_and_drop() {
    let mut rt = JsRuntime::new().unwrap();
    rt.evaluate_script("let tag = 'main'; var g = 1;").unwrap();

    let child = rt.create_realm().unwrap();
    assert_ne!(child, RealmId::MAIN);
    let prev = rt.enter_realm(child);
    assert_eq!(prev, RealmId::MAIN);
    rt.evaluate_script("let tag = 'child'; var g = 2;").unwrap();
    assert_str(rt.evaluate_script("tag").unwrap(), "child");

    rt.enter_realm(RealmId::MAIN);
    assert_str(rt.evaluate_script("tag").unwrap(), "main");

    rt.expose_realm_global(RealmId::MAIN, "frameWin", child).unwrap();
    assert_num(rt.evaluate_script("frameWin.g").unwrap(), 2.0);

    assert!(rt.drop_realm(child));
    assert!(!rt.drop_realm(RealmId::MAIN));
    let _ = rt.enter_realm(child);
    assert!(rt.evaluate_script("1").is_err(), "dropped realm must reject evaluation");
    rt.enter_realm(RealmId::MAIN);
}

#[test]
fn host_scripts_slots_private_symbols_and_caching() {
    let mut rt = JsRuntime::new().unwrap();
    rt.reserve_host_slots(&["state"]).unwrap();
    rt.reserve_shared_slots(&["bus"]).unwrap();
    rt.define_private_symbols(&["secret"]).unwrap();

    rt.evaluate_with_host("__rk.state = 7; __rk.shared.bus = 'ok';").unwrap();
    assert_str(
        rt.evaluate_with_host("return __rk.state + ':' + __rk.shared.bus + ':' + typeof __rk.secret;").unwrap(),
        "7:ok:symbol",
    );

    // Host args and per-realm function caching.
    let before = rt.host_script_compiles();
    assert_str(
        rt.evaluate_with_host_args("return __a[0] + '-' + __a[1];", &["a", "b"]).unwrap(),
        "a-b",
    );
    let after_first = rt.host_script_compiles();
    assert_eq!(after_first, before + 1);
    assert_str(
        rt.evaluate_with_host_args("return __a[0] + '-' + __a[1];", &["x", "y"]).unwrap(),
        "x-y",
    );
    assert_eq!(rt.host_script_compiles(), after_first, "repeated host body must hit cache");

    // Shared slot visible from a second realm.
    let child = rt.create_realm().unwrap();
    rt.enter_realm(child);
    assert_str(rt.evaluate_with_host("return __rk.shared.bus;").unwrap(), "ok");
    rt.enter_realm(RealmId::MAIN);
}

#[test]
fn host_functions_handles_gc_finalization_and_script_runner() {
    struct DropCounter(Arc<AtomicUsize>);
    impl Drop for DropCounter {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    let mut rt = JsRuntime::new().unwrap();
    rt.register_host_function(
        "__add",
        2,
        Box::new(|args| match (args.first(), args.get(1)) {
            (Some(JsValue::Number(a)), Some(JsValue::Number(b))) => JsValue::Number(a + b),
            _ => JsValue::Undefined,
        }),
    )
    .unwrap();
    assert_num(rt.evaluate_script("__add(19, 23)").unwrap(), 42.0);

    let dropped = Arc::new(AtomicUsize::new(0));
    let d = dropped.clone();
    rt.register_handle_function(
        "__makeHandle",
        1,
        Box::new(move |_| Some(Box::new(DropCounter(d.clone())))),
    )
    .unwrap();
    rt.evaluate_script("var h = __makeHandle();").unwrap();
    rt.collect_gc();
    assert_eq!(dropped.load(Ordering::SeqCst), 0, "live handle must stay alive");
    rt.evaluate_script("h = null;").unwrap();
    rt.collect_gc();
    assert_eq!(dropped.load(Ordering::SeqCst), 1, "collected handle must drop Rust payload");

    rt.register_script_runner("__runClassic").unwrap();
    assert_num(
        rt.evaluate_script("__runClassic('let fromRunner = 99; fromRunner + 1')").unwrap(),
        100.0,
    );
    assert_num(rt.evaluate_script("fromRunner").unwrap(), 99.0);
}

#[test]
fn kept_function_console_promises_and_bytes() {
    let mut rt = JsRuntime::new().unwrap();
    let logs = Arc::new(Mutex::new(Vec::<(LogLevel, String)>::new()));
    let logs_cb = logs.clone();
    rt.set_console_handler(Box::new(move |level, msg, _, _| {
        logs_cb.lock().unwrap().push((level, msg.to_owned()));
    }));

    rt.evaluate_script("console.log('hello', 123);").unwrap();
    rt.flush_console();
    let captured = logs.lock().unwrap();
    assert_eq!(captured.len(), 1);
    assert!(matches!(captured[0].0, LogLevel::Log));
    assert_eq!(captured[0].1, "hello 123");

    // Kept function survives global deletion.
    rt.evaluate_script("globalThis.fnKeep = function(x) { return x + '!'; };").unwrap();
    let kept = rt.keep_function("fnKeep").unwrap();
    rt.evaluate_script("delete globalThis.fnKeep;").unwrap();
    assert_str(
        rt.call_kept(kept, &[JsValue::String("kept".into())]).unwrap(),
        "kept!",
    );

    // Promises / async / await microtask draining.
    rt.evaluate_script("var asyncOut = 0; (async () => { asyncOut = await Promise.resolve(77); })();").unwrap();
    assert_num(rt.evaluate_script("asyncOut").unwrap(), 77.0);

    // Byte stash + __rk.takeBytes / utf8Encode / base64Decode / netSync / modal.
    rt.stash_bytes(1, vec![10, 20, 30]);
    assert!(rt.stash_base64(2, "aGk="));
    assert_str(
        rt.evaluate_with_host(
            "var a = new Uint8Array(__rk.takeBytes(1)); \
             var b = new Uint8Array(__rk.takeBytes(2)); \
             var c = __rk.utf8Encode('AB'); \
             var d = __rk.base64Decode('Q0Q='); \
             return [a[0], a[2], b[0], b[1], c[0], d[1]].join(',');",
        )
        .unwrap(),
        "10,30,104,105,65,68",
    );

    rt.set_realm_origin(RealmId::MAIN, "https://example.test");
    rt.set_sync_net_handler(Some(Rc::new(|req| format!("net:{req}"))));
    rt.set_modal_handler(Some(Rc::new(|origin, body| format!("{origin}|{body}"))));
    assert_str(
        rt.evaluate_with_host("return __rk.netSync('ping') + '!' + __rk.modal(0, 'hi');").unwrap(),
        "net:ping!https://example.test|hi",
    );
}

#[test]
fn unobserved_rejections_release_their_reasons() {
    let mut rt = JsRuntime::new().unwrap();
    rt.evaluate_script(r#"
        var live, dead, saved;
        (() => {
            const a = {}, b = {};
            live = new WeakRef(a);
            dead = new WeakRef(b);
            saved = Promise.reject(a);
            Promise.reject(b);
        })();
    "#).unwrap();
    rt.collect_gc();
    let result = rt.evaluate_script("!!live.deref() && dead.deref() === undefined").unwrap();
    assert!(matches!(result, JsValue::Boolean(true)), "{result:?}");
    rt.evaluate_script("var seen = false; saved.catch(v => { seen = v === live.deref() }); saved = null").unwrap();
    assert!(matches!(rt.evaluate_script("seen").unwrap(), JsValue::Boolean(true)));
    rt.collect_gc();
    assert!(matches!(rt.evaluate_script("live.deref()").unwrap(), JsValue::Undefined));
}

#[test]
fn blobs_error_reporting_unsupported_and_default_locale() {
    let mut rt = JsRuntime::new().unwrap();
    rt.set_realm_origin(RealmId::MAIN, "https://app.test");
    rt.set_blob_random(|n| Some(vec![0x42; n]));
    rt.set_blob_store_limit(16);

    assert_str(
        rt.evaluate_with_host(
            "var r = __rk.blobUrl(0, __rk.utf8Encode('hello'), 'text/plain'); \
             var got = __rk.blobGet(0, r[0]); \
             var over = __rk.blobUrl(0, new Uint8Array(32), 'application/octet-stream'); \
             __rk.blobRevoke(0, r[0]); \
             var after = __rk.blobGet(0, r[0]); \
             return [r[0].startsWith('blob:https://app.test/'), r[1], got[0].byteLength, got[1], over[1], after === undefined].join(',');",
        )
        .unwrap(),
        "true,true,5,text/plain,false,true",
    );

    rt.set_error_reports(true, false);
    rt.evaluate_with_host(
        "__rk.reportError(new TypeError('secret token')); \
         __rk.unsupported('Window', 'foo'); \
         __rk.unsupported('Window', 'foo');",
    )
    .unwrap();
    assert_eq!(rt.take_reported_errors(), vec!["TypeError: secret token".to_owned()]);
    let reports = rt.take_error_reports();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].name, Some("TypeError"));
    assert_eq!(reports[0].message, None);
    assert_eq!(reports[0].message_len, Some("secret token".len()));
    let unsup = rt.take_unsupported();
    assert_eq!(unsup.len(), 1);
    assert_eq!((unsup[0].0.as_str(), unsup[0].1.as_str(), unsup[0].2), ("Window", "foo", 2));

    assert!(rustkit_js::set_intl_default_locale("en-US"));
    assert!(!rustkit_js::set_intl_default_locale("not_a_tag!!!"));

    // Repeated locale changes overwrite owned storage (no leak) and propagate to live runtimes.
    for tag in ["en", "en-US", "en", "en-US"] {
        assert!(rustkit_js::set_intl_default_locale(tag));
        assert_str(
            rt.evaluate_script("new Intl.ListFormat().resolvedOptions().locale").unwrap(),
            tag,
        );
    }
}

#[test]
fn wrapped_host_compile_errors_are_parse_errors_and_leave_the_runtime_usable() {
    let mut rt = JsRuntime::new().unwrap();
    for result in [rt.install_with_host("let = ;"), rt.evaluate_with_host("let = ;")] {
        assert!(matches!(result, Err(rustkit_js::JsError::ParseError(_))));
    }
    assert_num(rt.install_with_host("return 42;").unwrap(), 42.0);
    assert_num(rt.evaluate_with_host("return 43;").unwrap(), 43.0);
}

#[test]
fn vm_type_errors_expose_messages_and_module_exports_async_and_generators() {
    let mut rt = JsRuntime::new().unwrap();
    rt.set_error_reports(true, true);

    // Reading e.message and String(e) on VM-thrown TypeErrors must never abort with NOT_BUILT.
    assert_str(
        rt.evaluate_script(
            "(() => {\n\
                const cases = [\n\
                    () => { const x = null; return x.prop; },\n\
                    () => { const f = 1; return f(); },\n\
                    () => { return new ({})(); },\n\
                    () => { for (const x of 1) {} },\n\
                ];\n\
                return cases.map(fn => {\n\
                    try { fn(); return 'no-throw'; } catch (e) { return `${e.name}:${e.message.length > 0}:${String(e).includes(e.message)}`; }\n\
                }).join('|');\n\
            })()",
        )
        .unwrap(),
        "TypeError:true:true|TypeError:true:true|TypeError:true:true|TypeError:true:true",
    );

    // Uncaught VM TypeError reports a non-empty message (with property name) to ErrorReport when keep_text is true.
    let err = rt.evaluate_script("const o = null; o.boom;");
    assert!(err.is_err());
    let reports = rt.take_error_reports();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].name, Some("TypeError"));
    assert_eq!(
        reports[0].message.as_deref(),
        Some("Cannot read properties of null (reading 'boom')"),
        "expected property-named TypeError message in ErrorReport, got {:?}",
        reports[0]
    );

    // Bracket read/write and setting on nullish values include the property name without running key coercion.
    assert_str(
        rt.evaluate_script(
            "(() => {\n\
                let coerced = false;\n\
                const k = { toString() { coerced = true; return 'bad'; } };\n\
                const msgs = [\n\
                    () => { const u = undefined; return u.foo; },\n\
                    () => { const u = undefined; return u['bar']; },\n\
                    () => { const u = undefined; return u[0]; },\n\
                    () => { const n = null; n.baz = 1; },\n\
                    () => { const u = undefined; u['qux'] = 1; },\n\
                    () => { const u = undefined; return u[k]; },\n\
                ].map(fn => { try { fn(); return ''; } catch (e) { return e.message; } });\n\
                return msgs.join('|') + '|coerced=' + coerced;\n\
            })()",
        )
        .unwrap(),
        "Cannot read properties of undefined (reading 'foo')|\
         Cannot read properties of undefined (reading 'bar')|\
         Cannot read properties of undefined (reading '0')|\
         Cannot set properties of null (setting 'baz')|\
         Cannot set properties of undefined (setting 'qux')|\
         Cannot read properties of undefined|coerced=false",
    );

    // ES module exporting default/named async functions, generators, and async generators.
    let entry = rt
        .begin_module(
            "https://example.test/entry.js",
            "import defAsync, { namedAsync, gen, asyncGen } from './lib.js';\n\
             import defGen from './g.js';\n\
             import defAsyncGen from './ag.js';\n\
             globalThis.__modOut = 'pending';\n\
             Promise.all([\n\
                 defAsync(),\n\
                 namedAsync(),\n\
                 (async () => { const a = []; for await (const x of asyncGen()) a.push(x); return a.join(','); })(),\n\
                 (async () => { const a = []; for await (const x of defAsyncGen()) a.push(x); return a.join(','); })(),\n\
             ]).then(r => { globalThis.__modOut = [...gen(), ...defGen()].join(',') + ':' + r.join('|'); });",
        )
        .unwrap();
    rt.supply_module(
        "https://example.test/lib.js",
        Ok(rustkit_js::FetchedModule {
            source: "export default async function () { return await Promise.resolve('da'); }\n\
                     export async function namedAsync() { return await Promise.resolve('na'); }\n\
                     export function* gen() { yield 1; yield 2; }\n\
                     export async function* asyncGen() { yield await Promise.resolve(3); yield 4; }"
                .to_owned(),
            final_url: "https://example.test/lib.js".to_owned(),
        }),
    );
    rt.supply_module(
        "https://example.test/g.js",
        Ok(rustkit_js::FetchedModule {
            source: "export default function* () { yield 5; yield 6; }".to_owned(),
            final_url: "https://example.test/g.js".to_owned(),
        }),
    );
    rt.supply_module(
        "https://example.test/ag.js",
        Ok(rustkit_js::FetchedModule {
            source: "export default async function* () { yield await Promise.resolve(7); yield 8; }".to_owned(),
            final_url: "https://example.test/ag.js".to_owned(),
        }),
    );
    assert_eq!(rt.poll_module(&entry), rustkit_js::ModuleState::Done);
    rt.run_jobs().unwrap();
    assert_str(rt.evaluate_script("globalThis.__modOut").unwrap(), "1,2,5,6:da|na|3,4|7,8");
}
