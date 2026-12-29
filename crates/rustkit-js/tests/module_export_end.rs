//! How a module may end (`export { a }` needs no semicolon), and what may follow `export default`: a function, `async` as the
//! start of one or as a name, any expression. Each answer has the default export's value. Pinned against Chrome for Testing
//! 148.0.7778.216 (`tools/parity_oracle/module_export_end_cases.json`, `js_cases_log.mjs --write`).
use rustkit_js::{FetchedModule, JsRuntime, JsValue, ModuleState};

const CASE: &str = "https://export-end.test/case.mjs";

/// Loads `source` as a module and reads its default export.
fn load(source: &str) -> String {
    let mut rt = JsRuntime::new().unwrap();
    // The error of a source that does not parse, which the import below would wrap in its own.
    if let Err(e) = JsRuntime::new().unwrap().begin_module(CASE, source) {
        return e;
    }
    let root = format!(
        "import * as m from '{CASE}'; let d = m.default; globalThis.answer = 'ok ' + (typeof d == 'function' ? 'function' : String(d));"
    );
    let handle = rt.begin_module("https://export-end.test/root.mjs", &root).expect("the root parses");
    for _ in 0..20 {
        for url in rt.take_module_requests() {
            let source = if url == CASE { source } else { url.url.strip_prefix("data:text/javascript,").expect("a data: module") };
            rt.supply_module(&url, Ok(FetchedModule { final_url: url.url.clone(), source: source.to_owned() }));
        }
        match rt.poll_module(&handle) {
            ModuleState::Loading | ModuleState::Evaluating => {}
            ModuleState::Done => {
                return match rt.evaluate_script("globalThis.answer") {
                    Ok(JsValue::String(s)) => s,
                    other => format!("{other:?}"),
                };
            }
            other => return format!("{other:?}"),
        }
    }
    "never done".into()
}

#[test]
fn a_module_loads_or_not_as_in_chrome() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../tools/parity_oracle/module_export_end_cases.json")).expect("cases");
    let mut wrong = Vec::new();
    for c in data["cases"].as_array().expect("cases") {
        let chrome = c["chrome"].as_str().expect("run js_cases_log.mjs --write");
        let got = load(c["source"].as_str().unwrap());
        if got != chrome && !(chrome == "SyntaxError" && got.starts_with("SyntaxError:")) {
            wrong.push(format!("{}: rustkit {got}, chrome {chrome}", c["name"]));
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}
