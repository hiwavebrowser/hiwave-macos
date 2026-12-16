//! Trusted Types (`window.trustedTypes`, TrustedHTML, TrustedScript, TrustedScriptURL): the API surface a page
//! sees with no CSP enforcement, against the pinned Chrome's answers (Chrome for Testing 148.0.7778.216,
//! `docs/diagnostics/2026-12-16/trusted-types-cft148.json`, made by the probe in the same folder's note).
//! Each case runs in a function scope and returns a string; the engine's string must equal Chrome's.
//!
//! Why it exists: YouTube's Closure code takes a URL-sanitising branch when `trustedTypes` is missing and
//! binds `hidden = "zClosurez"` on the search results renderer, so /results renders blank
//! (docs/diagnostics/2026-12-16). Run by `cargo test -p rustkit-bindings web_trusted_types`, the
//! rustkit-bindings suite (the gate's crate-suites stage).

use super::*;

const PIN: &str = include_str!("../../../docs/diagnostics/2026-12-16/trusted-types-cft148.json");

fn page() -> DomBindings {
    let b = DomBindings::new(JsRuntime::new().unwrap()).unwrap();
    let doc = Rc::new(Document::parse_html("<html><head></head><body></body></html>").unwrap());
    b.set_document(doc).unwrap();
    b.set_location(&url::Url::parse("http://127.0.0.1:8000/case").unwrap()).unwrap();
    b
}

fn run_case(b: &DomBindings, src: &str) -> String {
    let literal = serde_json::to_string(src).unwrap();
    let script = format!(
        "(function () {{ try {{ return String((function (s) {{ return eval(s); }})({literal})); }} \
         catch (e) {{ return 'THREW ' + e.name + ': ' + e.message; }} }})()"
    );
    match b.evaluate(&script).unwrap_or_else(|e| panic!("{src}: {e}")) {
        rustkit_js::JsValue::String(s) => s.to_string(),
        other => format!("{other:?}"),
    }
}

/// Cases whose Chrome answer carries Chrome's own wording: only the error name must match.
fn comparable(chrome: &str, ours: &str) -> bool {
    match (chrome.strip_prefix("THREW "), ours.strip_prefix("THREW ")) {
        (Some(c), Some(o)) => c.split(':').next() == o.split(':').next(),
        _ => chrome == ours,
    }
}

#[test]
fn trusted_types_answers_as_chrome_148_does() {
    let pin: serde_json::Value = serde_json::from_str(PIN).unwrap();
    let mut wrong = Vec::new();
    let cases = pin["cases"].as_array().unwrap();
    assert!(cases.len() >= 40, "the pin lost cases: {}", cases.len());
    for case in cases {
        let field = |k: &str| case[k].as_str().unwrap();
        let (name, src, chrome) = (field("name"), field("src"), field("value"));
        // One page per case: policies and the default policy are per document.
        let ours = run_case(&page(), src);
        if !comparable(chrome, &ours) {
            wrong.push(format!("{name}\n    chrome: {chrome}\n    ours:   {ours}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} differ:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}
