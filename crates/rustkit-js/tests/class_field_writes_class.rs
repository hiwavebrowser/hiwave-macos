//! A class field's initializer may change the class it belongs to: count instances in a static, add or
//! delete a property, freeze the class. A parent constructor may also return the class itself, so that
//! the fields and private methods land on it. Each case runs in its own context and must give Chrome's
//! answer; a case with no answer panicked.
//!
//! Expected values are Chrome for Testing 148.0.7778.216's answers:
//! `docs/diagnostics/2026-12-22/class_field_writes_class_cases.json`, written by
//! `tools/parity_oracle/js_cases_log.mjs --write`.

use rustkit_js::{JsRuntime, JsValue};
use std::panic::{AssertUnwindSafe, catch_unwind};

const CASES: &str = include_str!("../../../docs/diagnostics/2026-12-22/class_field_writes_class_cases.json");

/// The case's answer: its text run as a classic script, the completion value as a string, or the error.
fn run(js: &str) -> String {
    let mut ctx = JsRuntime::new().unwrap();
    match ctx.evaluate_script(&format!("String((0, eval)({}))", serde_json::to_string(js).unwrap())) {
        Ok(JsValue::String(s)) => s,
        Ok(other) => panic!("{other:?}"),
        Err(e) => format!("error: {e}"),
    }
}

#[test]
fn a_field_initializer_may_change_its_class_as_in_chrome() {
    let doc: serde_json::Value = serde_json::from_str(CASES).unwrap();
    assert_eq!(doc["chrome_version"].as_str(), Some("148.0.7778.216"));
    let cases = doc["cases"].as_array().unwrap();
    let mut wrong = Vec::new();
    for case in cases {
        let (name, js, want) =
            (case["name"].as_str().unwrap(), case["js"].as_str().unwrap(), case["chrome"].as_str().unwrap());
        let got = catch_unwind(AssertUnwindSafe(|| run(js))).unwrap_or_else(|_| "no answer".to_string());
        if got != want {
            wrong.push(format!("{name}: chrome {want:?}, here {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} differ:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}
