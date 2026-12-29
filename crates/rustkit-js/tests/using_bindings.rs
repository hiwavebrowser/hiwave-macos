//! `using` and `await using` declarations outside a block: in a function, arrow, method, generator,
//! async function, async generator and class static block body, in a `for (using ... of ...)` head, and in
//! eval code. Each case runs in its own context and must give Chrome's answer.
//!
//! Expected values are Chrome for Testing 148.0.7778.216's answers:
//! `docs/diagnostics/2026-11-17/using_binding_cases.json`, written by
//! `tools/parity_oracle/js_cases_log.mjs --write`. The cases use null and undefined
//! resources, which need no `Symbol.dispose`.

use rustkit_js::{JsRuntime, JsValue, FetchedModule};
use std::panic::{AssertUnwindSafe, catch_unwind};

const CASES: &str = include_str!("../../../docs/diagnostics/2026-11-17/using_binding_cases.json");

/// The case's answer as the oracle reads it: the value (or the promise's value) as a string.
fn run(js: &str) -> String {
    let mut ctx = JsRuntime::new().unwrap();
    let src = format!("globalThis.__r = 'pending'; Promise.resolve({js}).then(String).then(function (v) {{ globalThis.__r = v; }});");
    if let Err(e) = ctx.evaluate_script(&src) {
        return format!("error: {e}");
    }
    if let Err(e) = ctx.run_jobs() {
        return format!("jobs error: {e}");
    }
    match ctx.evaluate_script("__r").unwrap() { JsValue::String(s) => s, other => panic!("{other:?}") }
}

/// The module case's source: the oracle imports it as a data: URL module, which this harness cannot load,
/// so it runs here through the module API.
const MODULE_SRC: &str = "using x = null; await using y = undefined; export default \"ok \" + x + \" \" + y;";

/// A module's default export as a string, after it is linked and evaluated.
fn run_module(src: &str) -> String {
    let mut ctx = JsRuntime::new().unwrap();
    const URL: &str = "https://module.test/resource.js";
    ctx.evaluate_script("import('https://module.test/resource.js').then(m => globalThis.__r = m.default)").unwrap();
    ctx.run_jobs().unwrap();
    assert_eq!(ctx.take_module_requests(), vec![URL.to_string()]);
    ctx.supply_module(URL, Ok(FetchedModule { final_url: URL.into(), source: src.into() }));
    ctx.run_jobs().unwrap();
    match ctx.evaluate_script("__r").unwrap() { JsValue::String(s) => s, other => panic!("{other:?}") }
}

#[test]
fn using_declarations_outside_a_block_answer_as_chrome_does() {
    let doc: serde_json::Value = serde_json::from_str(CASES).unwrap();
    assert_eq!(doc["chrome_version"].as_str(), Some("148.0.7778.216"));
    let cases = doc["cases"].as_array().unwrap();
    let mut wrong = Vec::new();
    for case in cases {
        let (name, js, want) =
            (case["name"].as_str().unwrap(), case["js"].as_str().unwrap(), case["chrome"].as_str().unwrap());
        let got = if name == "module_top_level" {
            assert!(js.contains("using x = null; await using y = undefined; export default"), "{js}");
            catch_unwind(AssertUnwindSafe(|| run_module(MODULE_SRC))).unwrap_or_else(|_| "no answer".to_string())
        } else {
            catch_unwind(AssertUnwindSafe(|| run(js))).unwrap_or_else(|_| "no answer".to_string())
        };
        if got != want {
            wrong.push(format!("{name}: chrome {want:?}, here {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} differ:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}
