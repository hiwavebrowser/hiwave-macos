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
