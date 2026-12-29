//! A `var` named as a parameter, in a function with a default, a pattern or a computed parameter. It is a new binding
//! that starts with the parameter's value (FunctionDeclarationInstantiation step 28.f). Every call of such a function
//! threw a `ReferenceError`. Pinned against Chrome for Testing 148.0.7778.216
//! (`tools/parity_oracle/param_default_var_cases.json`, `js_cases_log.mjs --write`).
use rustkit_js::{JsRuntime, JsValue};

#[test]
fn a_var_named_as_a_parameter_starts_with_its_value() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../tools/parity_oracle/param_default_var_cases.json")).expect("cases");
    let mut wrong = Vec::new();
    for c in data["cases"].as_array().expect("cases") {
        let chrome = c["chrome"].as_str().expect("run js_cases_log.mjs --write");
        let got = match JsRuntime::new().unwrap().evaluate_script(c["js"].as_str().unwrap()) {
            Ok(JsValue::String(s)) => s,
            Ok(JsValue::Number(n)) => n.to_string(),
            other => format!("{other:?}"),
        };
        if got != chrome {
            wrong.push(format!("{}:\n  rustkit {got}\n  chrome  {chrome}", c["name"]));
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}
