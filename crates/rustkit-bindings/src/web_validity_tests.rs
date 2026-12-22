//! Constraint validation (web_validity.js) against Chrome for Testing 148.0.7778.216, en-US:
//! docs/diagnostics/2026-12-21/form_validity_cases.json and form_validity_cft148.json (form_validity_probe.mjs),
//! read by the same script in both.

use super::*;
use rustkit_dom::Document;
use std::rc::Rc;

const CASES: &str = include_str!("../../../docs/diagnostics/2026-12-21/form_validity_cases.json");
const CHROME: &str = include_str!("../../../docs/diagnostics/2026-12-21/form_validity_cft148.json");
const READ: &str = include_str!("../../../docs/diagnostics/2026-12-21/form_validity_read.js");

fn bound(html: &str) -> DomBindings {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    b.set_document(Rc::new(Document::parse_html(&format!("<!doctype html><body>{html}")).unwrap())).unwrap();
    b.set_location(&Url::parse("https://site.test/page").unwrap()).unwrap();
    b
}

fn ev(b: &DomBindings, script: &str) -> String {
    match b.evaluate(script).unwrap() {
        JsValue::String(s) => s,
        other => panic!("{script} answered {other:?}"),
    }
}

/// Not judged, with why: the URL parser here refuses a space in a host; Chrome gives a valid control in a
/// reversed time range a message that nothing shows.
const KNOWN: [&str; 2] = ["url 'https://a b'", "time min=22:00 max=06:00 value=23:00"];

#[test]
fn every_control_has_chromes_flags_and_message() {
    let cases: Vec<serde_json::Value> = serde_json::from_str(CASES).unwrap();
    let chrome: serde_json::Value = serde_json::from_str(CHROME).unwrap();
    assert!(cases.len() > 180, "{}", cases.len());
    let mut differ = Vec::new();
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        let b = bound(case["html"].as_str().unwrap());
        // The last three fields are the selectors' (`:valid`, `:invalid`, `:required`), the style engine's.
        let judged = |row: &str| row.rsplitn(4, " | ").last().unwrap().to_string();
        let got = judged(&ev(&b, &format!("({READ})({})", case["setup"])));
        let want = judged(chrome["rows"][name].as_str().unwrap());
        if got != want && !KNOWN.contains(&name) {
            differ.push(format!("{name}\n    got    {got}\n    Chrome {want}"));
        }
    }
    assert!(differ.is_empty(), "{} of {} differ:\n{}", differ.len(), cases.len(), differ.join("\n"));
}
