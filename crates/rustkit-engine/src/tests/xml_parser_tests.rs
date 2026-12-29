//! `DOMParser`'s XML types. All of them threw NotSupportedError: linkedin.com, which fetches its logo and icons as SVG text
//! and puts the parsed tree in the page, showed none.
//!
//! `tools/parity_oracle/xml_parser_cases.json` holds the expressions and what Chrome for Testing 148.0.7778.216 answers
//! (`xml_parser_log.mjs --write`).

use super::*;

/// Answers that differ and why. One that starts to match fails the test, so the list cannot go stale.
const GAPS: &[(&str, &str)] = &[];

#[test]
fn xml_parses_as_in_chrome() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/xml_parser_cases.json")).expect("case file");
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
    engine.load_html(id, "<!doctype html><body></body>").expect("load_html");
    let prelude = data["prelude"].as_str().unwrap();
    engine.execute_script(id, prelude).expect("prelude");
    let mut differ = Vec::new();
    for case in data["cases"].as_array().expect("cases") {
        let (name, js) = (case["name"].as_str().unwrap(), case["js"].as_str().unwrap());
        let want = case["expect"].as_str().expect("run xml_parser_log.mjs --write");
        // Encoded, so that no quoting of the answer is in the way.
        let script = format!("(function () {{ try {{ return encodeURIComponent(String((0, eval)({js:?}))); }} catch (e) {{ return encodeURIComponent('threw ' + e); }} }})()");
        let raw = engine.execute_script(id, &script).expect("script");
        let raw = raw.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&raw);
        let got = url::form_urlencoded::parse(format!("v={raw}").as_bytes()).next().map(|(_, v)| v.into_owned()).unwrap_or_default();
        let gap = GAPS.iter().any(|(n, _)| *n == name);
        if (got == want) == gap {
            differ.push(format!("{name}: {js}\n    got  {got:?}\n    want {want:?}{}", if gap { " (listed as a gap)" } else { "" }));
        }
    }
    assert!(differ.is_empty(), "{} answers differ from Chrome 148:\n{}", differ.len(), differ.join("\n"));
}

/// Hostile text ends in an error, not a hang or a crash: deep nesting, a long run of `&`, an unterminated everything, and
/// comments that never end after a DOCTYPE.
#[test]
fn hostile_xml_is_an_error() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
    engine.load_html(id, "<!doctype html><body></body>").expect("load_html");
    for text in ["'<a>'.repeat(100000)", "'<a>' + '&'.repeat(200000)", "'<a b=\"' + 'x'.repeat(200000)", "'<!DOCTYPE a ['", "'<!DOCTYPE a><a>' + '<!--'.repeat(300000)", "'<a><!--'", "'<a><![CDATA['", "'<a><?p'", "'<a '", "'<'", "'</a>'"] {
        let answer = engine
            .execute_script(id, &format!("String(new DOMParser().parseFromString({text}, 'text/xml').getElementsByTagName('parsererror').length)"))
            .expect("script");
        assert!(answer.contains('1'), "{text}: {answer}");
    }
}
