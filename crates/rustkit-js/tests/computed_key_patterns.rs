//! A pattern with a computed key (`{ [key]: value = 1 }`) as an arrow function's parameter or an assignment's target. The
//! parser reads such a pattern as an object literal first and turns it into a pattern afterwards. Pinned against Chrome for
//! Testing 148.0.7778.216 (`tools/parity_oracle/computed_key_pattern_cases.json`, `js_cases_log.mjs --write`).
use rustkit_js::{JsRuntime, JsValue};

#[test]
fn computed_keys_in_patterns_answer_as_chrome_does() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../tools/parity_oracle/computed_key_pattern_cases.json")).expect("cases");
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
