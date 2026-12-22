//! `setHTMLUnsafe`, `getHTML` and `parseHTMLUnsafe` (HTML §8.5), and what
//! they need of shadow roots. `html_unsafe_cases.json` holds a name and an
//! expression each; `html_unsafe_chrome148.json` what Chrome for Testing
//! 148.0.7778.216 answers, in the same order.

use crate::DomBindings;
use rustkit_dom::Document;
use rustkit_js::{JsRuntime, JsValue};
use std::rc::Rc;

#[test]
fn the_unsafe_html_methods_answer_as_chrome_148() {
    let cases: Vec<(String, String)> = serde_json::from_str(include_str!("html_unsafe_cases.json")).unwrap();
    let wanted: Vec<String> = serde_json::from_str(include_str!("html_unsafe_chrome148.json")).unwrap();
    assert_eq!(cases.len(), wanted.len());
    let mut wrong = Vec::new();
    for ((name, script), wanted) in cases.iter().zip(&wanted) {
        let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
        b.set_document(Rc::new(Document::parse_html("<!doctype html><body></body>").unwrap())).unwrap();
        let got = match b.evaluate(script) {
            Ok(JsValue::String(s)) => s,
            other => format!("{other:?}"),
        };
        if got != *wanted {
            wrong.push(format!("{name}\n  wanted {wanted}\n  got    {got}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
