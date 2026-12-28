//! Literal evaluation and fresh RegExp state against Chrome 148.
use rustkit_js::{JsRuntime, JsValue};

fn run(rt: &mut JsRuntime, js: &str) -> String {
    match rt.evaluate_script(js) {
        Ok(JsValue::String(s)) => s,
        other => format!("{other:?}"),
    }
}

#[test]
fn every_regex_literal_evaluation_is_a_new_object() {
    let mut rt = JsRuntime::new().unwrap();

    // The count: 1000 evaluations of one literal, in a loop and in a called function.
    let looped = run(
        &mut rt,
        "(function(){var n=0;for(var i=0;i<1000;i++){if(/(\\d+)-(\\w+)/.test(i+'-x'))n++}return String(n)})()",
    );
    let called = run(
        &mut rt,
        "(function(){function f(s){return /a+b/g.test(s)}var n=0;for(var i=0;i<1000;i++){if(f('xaab'))n++}return String(n)})()",
    );
    let mut wrong = Vec::new();
    if (looped.as_str(), called.as_str()) != ("1000", "1000") {
        wrong.push(format!("results {looped} / {called}, expected 1000 / 1000"));
    }
    // The semantics, against Chrome.
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../tools/parity_oracle/regex_literal_cases.json")).expect("cases");
    for c in data["cases"].as_array().expect("cases") {
        let chrome = c["chrome"].as_str().expect("run js_cases_log.mjs --write");
        let got = run(&mut rt, c["js"].as_str().unwrap());
        if got != chrome {
            wrong.push(format!("{}:\n  rustkit {got}\n  chrome  {chrome}", c["name"]));
        }
    }
    assert!(wrong.is_empty(), "{} differ\n{}", wrong.len(), wrong.join("\n"));
}
