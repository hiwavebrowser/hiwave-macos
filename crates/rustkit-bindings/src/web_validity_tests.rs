//! Constraint validation (web_validity.js) against Chrome for Testing 148.0.7778.216, en-US:
//! docs/diagnostics/2026-12-21/form_validity_cases.json and form_validity_cft148.json (form_validity_probe.mjs),
//! read by the same script in both.

use super::*;
use rustkit_dom::Document;
use std::rc::Rc;

const CASES: &str = include_str!("../../../docs/diagnostics/2026-12-21/form_validity_cases.json");
const CHROME: &str = include_str!("../../../docs/diagnostics/2026-12-21/form_validity_cft148.json");
const IDN: &str = include_str!("../../../docs/diagnostics/2026-12-23/email_idn_cft148.json");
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
        // A control without one of the members is a difference like any other, so every row is compared.
        let got = match b.evaluate(&format!("({READ})({})", case["setup"])) {
            Ok(JsValue::String(row)) => judged(&row),
            other => format!("no answer: {other:?}").chars().take(60).collect(),
        };
        let want = judged(chrome["rows"][name].as_str().unwrap());
        if got != want && !KNOWN.contains(&name) {
            differ.push(format!("{name}\n    got    {got}\n    Chrome {want}"));
        }
    }
    assert!(differ.is_empty(), "{} of {} differ:\n{}", differ.len(), cases.len(), differ.join("\n"));
}

/// form_report_cft148.json, `typed`: only what the user typed is too short or too long.
#[test]
fn lengths_count_only_what_the_user_typed() {
    let b = bound("<input minlength=5 maxlength=6>");
    let read = "(function () { var el = document.querySelector('input'), v = el.validity; \
                return [v.tooShort, v.tooLong, v.valid, el.validationMessage].join(); })()";
    let node = match b.evaluate("var el = document.querySelector('input'); el.value = 'abc'; el.validity.valid").unwrap() {
        JsValue::Boolean(true) => b.document().unwrap().get_elements_by_tag_name("input")[0].id.raw(),
        other => panic!("{other:?}"),
    };
    b.sync_control_value(node, "abc".into());
    let short = "Please lengthen this text to 5 characters or more (you are currently using 3 characters).";
    assert_eq!(ev(&b, read), format!("true,false,false,{short}"));
    assert_eq!(b.validation_message(node).unwrap(), short);
    b.sync_control_value(node, "a".into());
    assert!(ev(&b, read).ends_with("(you are currently using 1 character)."));
    b.sync_control_value(node, "abcdefgh".into());
    assert_eq!(
        ev(&b, read),
        "false,true,false,Please shorten this text to 6 characters or less (you are currently using 8 characters)."
    );
    b.evaluate("el.value = 'abc'").unwrap();
    assert_eq!(ev(&b, read), "false,false,true,");
}

#[test]
fn a_report_reaches_the_engine_with_its_message_and_a_check_does_not() {
    let b = bound("<form id=f><input id=a pattern=x value=y title='One x'><input id=b required></form>");
    let id = |name: &str| b.document().unwrap().get_element_by_id(name).unwrap().id.raw();
    b.evaluate("f.checkValidity()").unwrap();
    assert_eq!(b.take_validity_report(), None);
    b.evaluate("f.reportValidity()").unwrap();
    let report = b.take_validity_report().expect("a report");
    assert_eq!((report.node, report.message.as_str(), report.hint.as_str()), (id("a"), "Please match the requested format.", "One x"));
    assert_eq!(ev(&b, "document.activeElement.id"), "a");
    b.evaluate("a.oninvalid = function (e) { e.preventDefault(); }; f.requestSubmit()").unwrap();
    let report = b.take_validity_report().expect("a report");
    assert_eq!((report.node, report.message.as_str(), report.hint.as_str()), (id("b"), "Please fill out this field.", ""));
    assert!(b.take_submit_requests().is_empty());
    b.evaluate("document.getElementById('b').setCustomValidity('Taken'); document.getElementById('b').reportValidity()").unwrap();
    assert_eq!(b.take_validity_report().map(|r| r.message).as_deref(), Some("Taken"));
}

#[test]
fn a_pages_own_methods_and_value_do_not_answer_for_the_browser() {
    let b = bound("<form id=f><input id=a required></form>");
    b.evaluate(
        "a.checkValidity = function () { return true; }; \
         Object.defineProperty(a, 'value', { get: function () { return 'x'; } }); f.requestSubmit()",
    )
    .unwrap();
    assert!(b.take_submit_requests().is_empty());
    assert!(b.take_validity_report().is_some());
}

/// One check of a select looks at each of its options a fixed number of times.
#[test]
fn a_selects_check_walks_its_options_once() {
    let options: String = (0..250).map(|i| format!("<option>{i}</option>")).collect();
    let b = bound(&format!("<select required>{options}</select>"));
    let read = "(function () { var closest = Element.prototype.closest, seen = 0, s = document.querySelector('select'); \
                Element.prototype.closest = function (q) { if (this.localName === 'option') seen++; return closest.call(this, q); }; \
                var valid = s.validity.valid; Element.prototype.closest = closest; return valid + ' ' + seen; })()";
    assert_eq!(ev(&b, read), "true 250");
}

fn idn(part: &str) -> Vec<Vec<String>> {
    let chrome: serde_json::Value = serde_json::from_str(IDN).unwrap();
    serde_json::from_value(chrome[part].clone()).unwrap()
}

/// `text`, typed into an email field with `attributes`: its value and message.
fn typed(attributes: &str, text: &str) -> (String, String) {
    let b = bound(&format!("<input id=e type=email {attributes}>"));
    let node = b.document().unwrap().get_element_by_id("e").unwrap().id.raw();
    b.sync_control_value(node, text.into());
    (ev(&b, "e.value"), ev(&b, "e.validationMessage"))
}

#[test]
fn a_typed_address_has_its_domain_in_ascii_as_in_chrome() {
    let mut differ = Vec::new();
    for row in idn("typed") {
        let [address, value, message, set] = &row[..] else { panic!("{row:?}") };
        let got = typed("", address);
        if got != (value.clone(), message.clone()) {
            differ.push(format!("{address} typed\n    got    {got:?}\n    Chrome {:?}", (value, message)));
        }
        let b = bound("<input id=e type=email>");
        b.evaluate(&format!("e.value = {}", serde_json::json!(address))).unwrap();
        let got = ev(&b, "e.validationMessage");
        if got != *set {
            differ.push(format!("{address} set\n    got    {got:?}\n    Chrome {set:?}"));
        }
    }
    for row in idn("attributes") {
        let [attributes, text, value, message] = &row[..] else { panic!("{row:?}") };
        let got = typed(attributes, text);
        if got != (value.clone(), message.clone()) {
            differ.push(format!("{attributes} {text}\n    got    {got:?}\n    Chrome {:?}", (value, message)));
        }
    }
    assert!(differ.is_empty(), "{} differ:\n{}", differ.len(), differ.join("\n"));
}

/// Script that writes the value it read leaves what the user typed, and another type of field has no such value.
#[test]
fn only_what_is_typed_in_an_email_field_is_converted() {
    let b = bound("<input id=e type=email><input id=t>");
    let id = |name: &str| b.document().unwrap().get_element_by_id(name).unwrap().id.raw();
    for name in ["e", "t"] {
        b.sync_control_value(id(name), "me@exämple.de".into());
    }
    assert_eq!(ev(&b, "e.value = e.value; e.value + ' ' + t.value"), "me@xn--exmple-cua.de me@exämple.de");
    assert!(b.take_value_writes().is_empty());
}

/// Each control is checked when its turn comes.
#[test]
fn an_invalid_listener_can_change_the_controls_after_it() {
    let mut differ = Vec::new();
    for row in idn("listeners") {
        let [html, script, want] = &row[..] else { panic!("{row:?}") };
        let b = bound(&format!("<form id=f>{html}</form>"));
        let got = ev(
            &b,
            &format!(
                "(function () {{ var answer, log = []; document.addEventListener('invalid', function (e) {{ log.push(e.target.id); }}, true); \
                 {script}; return [log.join(), String(answer), document.activeElement.id].join(' '); }})()"
            ),
        );
        if got != *want {
            differ.push(format!("{html}\n  {script}\n    got    {got}\n    Chrome {want}"));
        }
    }
    assert!(differ.is_empty(), "{} differ:\n{}", differ.len(), differ.join("\n"));
}

/// The time to read a control grows with its text, not with the square of it (which takes most of a minute here).
#[test]
fn a_very_long_text_is_read_once() {
    let n = 100_000;
    let mut slow = Vec::new();
    let (spaces, ones, ts) = (" ".repeat(n), "1".repeat(n), "T".repeat(n));
    for (html, text) in [
        ("<input type=email>", format!("a{spaces}a")),
        ("<input type=number>", format!("{ones}x")),
        ("<input type=number min=MIN>", "0".into()),
        ("<input type=datetime-local min='MIN\nx'>", "2020-01-01T00:00".into()),
    ] {
        let min = if html.contains("number") { &ones } else { &ts };
        let b = bound(&html.replace("MIN", min));
        b.evaluate(&format!("var el = document.querySelector('input'); el.value = '{text}'")).unwrap();
        let from = std::time::Instant::now();
        b.evaluate("el.validationMessage").unwrap();
        if from.elapsed().as_secs() >= 10 {
            slow.push(format!("{html}: {:?}", from.elapsed()));
        }
    }
    assert!(slow.is_empty(), "{slow:?}");
}
