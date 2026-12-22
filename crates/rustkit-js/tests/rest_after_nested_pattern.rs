//! `{ a: { x }, ...rest }`: the rest element leaves out a key that has a nested pattern. Declarations, assignments,
//! parameters, `for...of` heads and `catch`. Pinned against Chrome for Testing 148.0.7778.216
//! (`tools/parity_oracle/rest_after_nested_pattern_cases.json`, `js_cases_log.mjs --write`).
use rustkit_js::{JsRuntime, JsValue};

#[test]
fn rest_leaves_out_keys_with_a_nested_pattern() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../tools/parity_oracle/rest_after_nested_pattern_cases.json")).expect("cases");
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
