//! What web_form_writes.js adds. `form_writes_cases.json` holds a name and an
//! expression each; `form_writes_chrome148.json` what Chrome for Testing
//! 148.0.7778.216 answers, in the same order.

use crate::DomBindings;
use rustkit_dom::Document;
use rustkit_js::{JsRuntime, JsValue};
use std::rc::Rc;

#[test]
fn form_and_body_writes_answer_as_chrome_148() {
    let cases: Vec<(String, String)> = serde_json::from_str(include_str!("form_writes_cases.json")).unwrap();
    let wanted: Vec<String> = serde_json::from_str(include_str!("form_writes_chrome148.json")).unwrap();
    assert_eq!(cases.len(), wanted.len());
    let mut wrong = Vec::new();
    for ((name, script), wanted) in cases.iter().zip(&wanted) {
        let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
        b.set_document(Rc::new(Document::parse_html("<!doctype html><body><p>x</p></body>").unwrap())).unwrap();
        let script = format!("String((0, eval)({}))", serde_json::to_string(script).unwrap());
        let got = match b.evaluate(&script) {
            Ok(JsValue::String(s)) => s,
            other => format!("{other:?}"),
        };
        if got != *wanted {
            wrong.push(format!("{name}\n  wanted {wanted}\n  got    {got}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
