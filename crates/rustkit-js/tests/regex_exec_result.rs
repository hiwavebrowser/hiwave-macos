//! Browser-visible behavior pinned to Chrome 148.
use rustkit_js::{JsRuntime, JsValue};

fn run(rt: &mut JsRuntime, js: &str) -> String {
    match rt.evaluate_script(js) {
        Ok(JsValue::String(s)) => s,
        other => format!("{other:?}"),
    }
}

#[test]
fn regex_exec_result_matches_chrome() {
    let mut rt = JsRuntime::new().unwrap();
    let mut wrong = Vec::new();
    // The semantics, against Chrome.
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../tools/parity_oracle/regex_exec_result_cases.json")).expect("cases");
    for c in data["cases"].as_array().expect("cases") {
        let chrome = c["chrome"].as_str().expect("run js_cases_log.mjs --write");
        let got = run(&mut rt, c["js"].as_str().unwrap());
        if got != chrome {
            wrong.push(format!("{}:\n  rustkit {got}\n  chrome  {chrome}", c["name"]));
        }
    }
    assert!(wrong.is_empty(), "{} differ\n{}", wrong.len(), wrong.join("\n"));
}
