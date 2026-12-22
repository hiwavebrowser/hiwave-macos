//! How a module may end (`export { a }` needs no semicolon), and `export default async`, which starts a function or an
//! ordinary expression. Pinned against Chrome for Testing 148.0.7778.216
//! (`tools/parity_oracle/module_export_end_cases.json`, `js_cases_log.mjs --write`).
use rustkit_js::JsRuntime;

#[test]
fn a_module_parses_or_not_as_in_chrome() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../tools/parity_oracle/module_export_end_cases.json")).expect("cases");
    let mut wrong = Vec::new();
    for c in data["cases"].as_array().expect("cases") {
        let chrome = c["chrome"].as_str().expect("run js_cases_log.mjs --write");
        let mut rt = JsRuntime::new().unwrap();
        let got = match rt.begin_module("https://export-end.test/case.mjs", c["source"].as_str().unwrap()) {
            Ok(_) => "ok".to_owned(),
            Err(e) => e,
        };
        if got.split(':').next() != Some(chrome) {
            wrong.push(format!("{}: rustkit {got}, chrome {chrome}", c["name"]));
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}
