//! Dynamic `import()` contract shared by both runtime builds.
use rustkit_js::{FetchedModule, JsRuntime, JsValue};

fn text(rt: &mut JsRuntime, src: &str) -> String {
    match rt.evaluate_script(src).unwrap() {
        JsValue::String(s) => s,
        other => panic!("{src} -> {other:?}"),
    }
}

#[test]
fn dynamic_import_resolves_module_namespace_and_handles_failures() {
    let mut rt = JsRuntime::new().unwrap();
    rt.set_module_base("https://site.test/app/index.html");
    rt.evaluate_script(
        "globalThis.out = ''; \
         import('./mod.js').then(function (ns) { out = ns.answer + '|' + ns.default + '|' + Object.prototype.toString.call(ns); });",
    )
    .unwrap();
    let reqs = rt.take_module_requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].url, "https://site.test/app/mod.js");

    rt.supply_module(
        &reqs[0],
        Ok(FetchedModule {
            final_url: reqs[0].url.clone(),
            source: "export const answer = 42; export default 'hi';".into(),
        }),
    );
    rt.run_jobs().unwrap();
    assert_eq!(text(&mut rt, "out"), "42|hi|[object Module]");

    // Failed fetch rejects the returned promise instead of throwing synchronously.
    rt.evaluate_script(
        "globalThis.errName = ''; \
         import('./missing.js').then(function () { errName = 'ok'; }, function (e) { errName = e.name; });",
    )
    .unwrap();
    let reqs = rt.take_module_requests();
    assert_eq!(reqs.len(), 1);
    rt.supply_module(&reqs[0], Err("status 404".into()));
    rt.run_jobs().unwrap();
    assert_eq!(text(&mut rt, "errName"), "TypeError");

    // Specifier ToString failure rejects the promise asynchronously (never throws synchronously).
    rt.evaluate_script(
        "globalThis.badSpec = ''; \
         import({ toString: function () { throw new RangeError('boom'); } }).catch(function (e) { badSpec = e.name + ':' + e.message; });",
    )
    .unwrap();
    rt.run_jobs().unwrap();
    assert_eq!(text(&mut rt, "badSpec"), "RangeError:boom");
}

#[test]
fn an_import_of_a_cycle_s_member_waits_for_the_whole_cycle() {
    let mut rt = JsRuntime::new().unwrap();
    rt.set_module_base("https://site.test/index.html");
    rt.evaluate_script("globalThis.log = ''; globalThis.gate = new Promise(function (go) { globalThis.open = go; }); import('./a.js'); 0").unwrap();
    for source in ["import './b.js'; await gate; log += 'a ';", "import './a.js'; log += 'b ';"] {
        let wanted = rt.take_module_requests();
        assert_eq!(wanted.len(), 1);
        rt.supply_module(&wanted[0], Ok(FetchedModule { final_url: wanted[0].url.clone(), source: source.into() }));
    }
    rt.evaluate_script("import('./b.js').then(function () { log += 'imported'; }); 0").unwrap();
    rt.run_jobs().unwrap();
    assert_eq!(text(&mut rt, "log"), "b ");
    rt.evaluate_script("open(); 0").unwrap();
    rt.run_jobs().unwrap();
    assert_eq!(text(&mut rt, "log"), "b a imported");
}

#[test]
fn register_module_script_function_bypasses_import_map_and_carries_integrity() {
    let mut rt = JsRuntime::new().unwrap();
    rt.set_module_base("https://site.test/app/index.html");
    rt.register_module_script_function("__modScript").unwrap();
    rt.evaluate_script(
        "globalThis.loaded = ''; \
         import(__modScript('https://site.test/app/el.js', 'sha256-abc')).then(function (ns) { loaded = String(ns.v); });",
    )
    .unwrap();
    let reqs = rt.take_module_requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].url, "https://site.test/app/el.js");
    assert_eq!(reqs[0].integrity.as_deref(), Some("sha256-abc"));
    rt.supply_module(
        &reqs[0],
        Ok(FetchedModule {
            final_url: reqs[0].url.clone(),
            source: "export const v = 9;".into(),
        }),
    );
    rt.run_jobs().unwrap();
    assert_eq!(text(&mut rt, "loaded"), "9");
}

/// A runtime that asked for `./m.js` with `import()`, with what it told the page of rejections in `told`, and is then
/// given the module's text. No turn comes after that but the one the text itself brings.
fn imported(source: &str) -> JsRuntime {
    let mut rt = JsRuntime::new().unwrap();
    rt.set_module_base("https://site.test/index.html");
    rt.evaluate_with_host("globalThis.told = ''; __rk.fireRejection = function (type) { told += type + ' '; return true; };").unwrap();
    rt.set_rejection_events(true);
    rt.set_error_reports(true, true);
    rt.evaluate_script("import('./m.js'); 0").unwrap();
    let wanted = rt.take_module_requests();
    assert_eq!(wanted.len(), 1);
    rt.supply_module(&wanted[0], Ok(FetchedModule { final_url: wanted[0].url.clone(), source: source.into() }));
    rt
}

/// The microtasks a module leaves at its first `await` are of the turn that began it: a promise it handles in one of
/// them was never unhandled.
#[test]
fn a_rejection_handled_after_the_modules_first_await_is_not_reported() {
    let mut rt = imported("const p = Promise.reject(new Error('x')); await 0; p.catch(() => {});");
    let reports = rt.take_error_reports();
    assert!(reports.is_empty(), "{reports:?}");
    assert_eq!(text(&mut rt, "told"), "");
}

#[test]
fn an_imported_module_goes_on_after_its_await_in_the_turn_that_began_it() {
    let mut rt = imported("await 0; globalThis.ready = 1; globalThis.other = import('./next.js'); export const v = 1;");
    // Read from the runtime first: an evaluation is a turn too.
    let asked: Vec<String> = rt.take_module_requests().into_iter().map(|wanted| wanted.url).collect();
    assert_eq!(asked, ["https://site.test/next.js"]);
    assert_eq!(text(&mut rt, "typeof ready"), "number");
}

/// A handler of `unhandledrejection` lets the module's `await` end: its `import()` is settled in that turn too.
#[test]
fn a_rejection_s_handler_can_let_an_import_finish() {
    let mut rt = imported("await new Promise(function (go) { globalThis.go = go; }); globalThis.ended = true;");
    rt.evaluate_with_host("__rk.fireRejection = function () { go(); return true; };").unwrap();
    rt.evaluate_script("globalThis.log = ''; import('./m.js').then(function () { log += 'settled'; }); 0").unwrap();
    rt.evaluate_document_script("Promise.reject(1);").unwrap();
    assert_eq!(text(&mut rt, "ended + ' ' + log"), "true settled");
}

/// Why a module was stopped is known when that happens. It is told the same later, of all that it stopped.
#[test]
fn a_module_that_the_deadline_stopped_says_so_in_later_turns() {
    let mut rt = JsRuntime::new().unwrap();
    rt.register_host_function("__host", 0, Box::new(|_| JsValue::Undefined)).unwrap();
    rt.set_module_base("https://site.test/index.html");
    rt.evaluate_script("import('./m.js').catch(function () {}); 0").unwrap();
    let give = |rt: &mut JsRuntime, source: &str| {
        let wanted = rt.take_module_requests();
        assert_eq!(wanted.len(), 1);
        rt.supply_module(&wanted[0], Ok(FetchedModule { final_url: wanted[0].url.clone(), source: source.into() }));
    };
    give(&mut rt, "import './dep.js';");
    rt.set_execution_deadline(Some(std::time::Instant::now() - std::time::Duration::from_millis(1)));
    give(&mut rt, "__host();");
    rt.set_execution_deadline(None);
    rt.take_dynamic_import_failures();
    for module in ["./m.js", "./dep.js", "./m.js"] {
        rt.evaluate_script(&format!("import('{module}').catch(function () {{}}); 0")).unwrap();
        let failures = rt.take_dynamic_import_failures();
        assert_eq!(failures.iter().map(|f| f.reason.as_str()).collect::<Vec<_>>(), ["Script execution interrupted"], "{module}");
        assert!(!rt.take_deadline_hit(), "{module}: nothing was stopped now");
    }
}

#[test]
fn the_record_of_failed_imports_is_bounded() {
    let mut rt = JsRuntime::new().unwrap();
    rt.set_module_base("https://site.test/index.html");
    rt.evaluate_script("for (var i = 0; i < 300; i++) import('bare' + i).catch(function () {}); 0").unwrap();
    let failures = rt.take_dynamic_import_failures();
    assert_eq!((failures.len(), failures[0].specifier.as_str(), failures[255].specifier.as_str()), (256, "bare44", "bare299"));
    assert!(rt.take_dynamic_import_failures().is_empty());

    let mut rt = imported("throw 'é'.repeat(1000);");
    let failures = rt.take_dynamic_import_failures();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].reason, "é".repeat(300));
}
