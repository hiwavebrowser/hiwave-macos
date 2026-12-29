//! A function declared in a block of sloppy code is also a `var` of the function around it (Annex B.3.2), whatever other
//! blocks declare and whether or not the parameters have defaults. Pinned against Chrome for Testing 148.0.7778.216
//! (`tools/parity_oracle/block_function_hoisting_cases.json`, `js_cases_log.mjs --write`).
use rustkit_js::{JsRuntime, JsValue};

#[test]
fn functions_in_blocks_are_hoisted_as_in_chrome() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../tools/parity_oracle/block_function_hoisting_cases.json")).expect("cases");
    let mut wrong = Vec::new();
    for c in data["cases"].as_array().expect("cases") {
        let chrome = c["chrome"].as_str().expect("run js_cases_log.mjs --write");
        let got = match JsRuntime::new().unwrap().evaluate_script(c["js"].as_str().unwrap()) {
            Ok(JsValue::String(s)) => s,
            other => format!("{other:?}"),
        };
        if got != chrome {
            wrong.push(format!("{}:\n  rustkit {got}\n  chrome  {chrome}", c["name"]));
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}
