//! Which functions in blocks are also `var`s of the function around them: one that an enclosing `let` keeps in its block is
//! not, even when another of its name is. Pinned against Chrome for Testing 148.0.7778.216
//! (`tools/parity_oracle/block_functions_by_declaration_cases.json`, `js_cases_log.mjs --write`).
use rustkit_js::{JsRuntime, JsValue};

/// A block function named `arguments` stays in its block where the function has an arguments object, as the specification
/// and test262 (`annexB/language/function-code/block-decl-func-skip-arguments.js`) say. Chrome writes it over the object.
const SPECIFIED: &[(&str, &str)] = &[
    ("arguments, no parameters", "object,object"),
    ("arguments, a default", "object,object"),
    ("arguments, a var of that name", "object"),
    ("arguments, a function of that name", "1"),
];

#[test]
fn each_block_function_is_hoisted_or_not_as_in_chrome() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../tools/parity_oracle/block_functions_by_declaration_cases.json")).expect("cases");
    let mut wrong = Vec::new();
    for c in data["cases"].as_array().expect("cases") {
        let chrome = c["chrome"].as_str().expect("run js_cases_log.mjs --write");
        let specified = SPECIFIED.iter().find(|(name, _)| c["name"] == *name);
        let chrome = specified.map_or(chrome, |(_, answer)| answer);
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
