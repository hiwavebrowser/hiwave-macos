//! `Date.parse` and `new Date(string)` for the formats browsers read besides the specification's: month names, slashes,
//! AM and PM, time zone names. Times without a zone are local; the cases compare those with `new Date(y, m, d, ...)`, so
//! they hold in any time zone. Pinned against Chrome for Testing 148.0.7778.216
//! (`tools/parity_oracle/date_parse_format_cases.json`, `js_cases_log.mjs --write`).
use rustkit_js::{JsRuntime, JsValue};

#[test]
fn dates_in_common_formats_parse_as_in_chrome() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../tools/parity_oracle/date_parse_format_cases.json")).expect("cases");
    let mut rt = JsRuntime::new().unwrap();
    let mut wrong = Vec::new();
    for c in data["cases"].as_array().expect("cases") {
        let chrome = c["chrome"].as_str().expect("run js_cases_log.mjs --write");
        let got = match rt.evaluate_script(c["js"].as_str().unwrap()) {
            Ok(JsValue::String(s)) => s,
            other => format!("{other:?}"),
        };
        if got != chrome {
            wrong.push(format!("{}: rustkit {got}, chrome {chrome}", c["name"]));
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}
