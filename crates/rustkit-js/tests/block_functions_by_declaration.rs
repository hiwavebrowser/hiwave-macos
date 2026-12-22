//! Which functions in blocks are also `var`s of the function around them: one that an enclosing `let` keeps in its block is
//! not, even when another of its name is. One named `arguments` acts as if `var arguments` stood beside it. Pinned against
//! Chrome for Testing 148.0.7778.216 (`tools/parity_oracle/block_functions_by_declaration_cases.json`,
//! `js_cases_log.mjs --write`).
use rustkit_js::{JsRuntime, JsValue};

#[test]
fn each_block_function_is_hoisted_or_not_as_in_chrome() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../tools/parity_oracle/block_functions_by_declaration_cases.json")).expect("cases");
    let mut wrong = Vec::new();
    for c in data["cases"].as_array().expect("cases") {
        let chrome = c["chrome"].as_str().expect("run js_cases_log.mjs --write");
        let got = match JsRuntime::new().unwrap().evaluate_script(c["js"].as_str().unwrap()) {
            Ok(JsValue::String(s)) => s,
            other => format!("{other:?}"),
        };
        if got != chrome {
            wrong.push(format!("{}:\n  rustkit {got}\n  chrome  {chrome}", c["name"]));
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}
