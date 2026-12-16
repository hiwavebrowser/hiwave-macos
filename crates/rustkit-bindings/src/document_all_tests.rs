//! `document.all` (Chrome for Testing 148.0.7778.216, `docs/diagnostics/2026-12-16/document-all-cft148.json`,
//! probe `document-all-probe.mjs`): an `HTMLAllCollection` with the `[[IsHTMLDDA]]` slot: `typeof` is
//! "undefined", it is falsy and loosely equal to `null`, but `=== undefined` is false.
//!
//! Why it exists: Polymer Resin's sanitiser wrapper is `(k, m, a, d) => d || d === document.all ? sanitise(d) : d`.
//! With no `document.all` that is `undefined === undefined`, so every undefined binding was sanitised to the
//! "zClosurez" sentinel and YouTube's /results renderer was bound `hidden = "zClosurez"`: a blank page.
//!
//! Left out of this test and of the change (the object has no exotic indexing and a fixed `[[Call]]`):
//! `document.all[0]`, `document.all.a` and `document.all(0)`; named in the PR as a follow-up row.
//! Run by `cargo test -p rustkit-bindings --lib document_all`, the rustkit-bindings suite (crate-suites stage).

use super::*;

const PIN: &str = include_str!("../../../docs/diagnostics/2026-12-16/document-all-cft148.json");
const LEFT_OUT: [&str; 4] = ["index", "byNameProp", "call0", "callStr"];

#[test]
fn document_all_answers_as_chrome_does() {
    let pin: serde_json::Value = serde_json::from_str(PIN).unwrap();
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    let doc = Rc::new(Document::parse_html(pin["page"].as_str().unwrap()).unwrap());
    b.set_document(doc).unwrap();
    b.set_location(&url::Url::parse("http://127.0.0.1:8000/case").unwrap()).unwrap();
    let mut wrong = Vec::new();
    let mut checked = 0;
    for case in pin["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        if LEFT_OUT.contains(&name) {
            continue;
        }
        let literal = serde_json::to_string(case["src"].as_str().unwrap()).unwrap();
        let script = format!(
            "(function () {{ try {{ return String((function (s) {{ return eval(s); }})({literal})); }} \
             catch (e) {{ return 'THREW ' + e.name; }} }})()"
        );
        let ours = match b.evaluate(&script).unwrap() {
            rustkit_js::JsValue::String(s) => s.to_string(),
            other => format!("{other:?}"),
        };
        let chrome = case["value"].as_str().unwrap();
        let chrome = match chrome.strip_prefix("THREW ") {
            Some(c) => format!("THREW {}", c.split(':').next().unwrap()),
            None => chrome.to_string(),
        };
        checked += 1;
        if ours != chrome {
            wrong.push(format!("{name}: chrome {chrome}, ours {ours}"));
        }
    }
    assert!(checked >= 25, "only {checked} cases ran");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
