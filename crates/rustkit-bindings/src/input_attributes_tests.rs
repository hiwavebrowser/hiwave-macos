//! web_input_attributes.js. `input_attributes_cases.json` holds a prelude and
//! an expression each (`R` reads one property with the attribute absent and at
//! several values, then sets it); `input_attributes_chrome148.json` what
//! Chrome for Testing 148.0.7778.216 answers, in the same order.

use crate::DomBindings;
use rustkit_dom::Document;
use rustkit_js::{JsRuntime, JsValue};
use serde_json::Value;
use std::rc::Rc;

#[test]
fn input_attributes_answer_as_chrome_148() {
    let cases: Value = serde_json::from_str(include_str!("input_attributes_cases.json")).unwrap();
    let wanted: Vec<String> = serde_json::from_str(include_str!("input_attributes_chrome148.json")).unwrap();
    let (prelude, cases) = (cases["prelude"].as_str().unwrap(), cases["cases"].as_array().unwrap());
    assert_eq!(cases.len(), wanted.len());
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_document(Rc::new(Document::parse_html("<!doctype html><body></body>").unwrap())).unwrap();
    let mut wrong = Vec::new();
    for (case, wanted) in cases.iter().zip(&wanted) {
        let script = format!("String((0, eval)({}))", Value::String(format!("{prelude}{}", case.as_str().unwrap())));
        let got = match b.evaluate(&script) {
            Ok(JsValue::String(s)) => s,
            other => format!("{other:?}"),
        };
        if got != *wanted {
            wrong.push(format!("{}\n  wanted {wanted}\n  got    {got}", case.as_str().unwrap()));
        }
    }
    assert!(wrong.is_empty(), "{} differ\n{}", wrong.len(), wrong.join("\n"));
}
