//! What a page sees of a `DOMException`, and of the `SuppressedError` of a `using` block, against Chrome 148 (docs/diagnostics/2026-12-31/dom_exception).

use rustkit_bindings::DomBindings;
use rustkit_dom::Document;
use rustkit_js::{spawn_script_thread, JsRuntime, JsValue};
use std::rc::Rc;

const CASES: &str = include_str!("../../../docs/diagnostics/2026-12-31/dom_exception/cases.js");
const CHROME: &str = include_str!("../../../docs/diagnostics/2026-12-31/dom_exception/cft148.txt");

/// The line without what a stack here does not have, in Chrome's or ours: a frame's column, and `Object.` before a method.
fn comparable(line: &str) -> String {
    let frames = line.split(" |     at ").enumerate().map(|(i, part)| {
        let Some((head, _column)) = part.rsplit_once(':').filter(|_| i > 0) else { return part.to_owned() };
        head.replacen("Object.", "", 1).replacen("EventTarget.", "", 1)
    });
    frames.collect::<Vec<_>>().join(" | at ")
}

#[test]
fn a_dom_exception_is_as_in_chrome() {
    let said = spawn_script_thread("dom-exception", || {
        let bindings = DomBindings::new(JsRuntime::new().expect("runtime")).expect("bindings");
        // Of the selectors the cases ask for, none is one.
        bindings.set_selector_matcher(Rc::new(|_, _, _| None));
        let document = Document::parse_html("<!doctype html><html><head></head><body></body></html>").expect("document");
        bindings.set_document(Rc::new(document)).expect("set_document");
        bindings.evaluate_named(CASES, "cases.js").expect("cases");
        match bindings.evaluate("lines").expect("lines") {
            JsValue::String(text) => text,
            other => panic!("{other:?}"),
        }
    });
    let said = said.unwrap().join().unwrap();
    let chrome: Vec<&str> = CHROME.lines().skip(1).collect();
    assert_eq!(said.lines().count(), chrome.len());
    let wrong: Vec<String> = said
        .lines()
        .zip(chrome)
        .filter(|(ours, chrome)| comparable(ours) != comparable(chrome))
        .map(|(ours, chrome)| format!("ours   {ours}\nchrome {chrome}"))
        .collect();
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}
