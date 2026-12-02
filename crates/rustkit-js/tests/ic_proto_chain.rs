//! IC-PROTO-CHAIN: a read site that finds its property several prototypes up (a DOM wrapper's
//! `nodeType` on Node.prototype, a method on a base class, `hasOwnProperty` on Object.prototype)
//! must keep answering what the spec says once it is cached: a value written on the holder, the name
//! shadowed anywhere below it (on the receiver, an intermediate prototype, by an accessor, in a
//! dictionary-mode prototype that takes the name in place), the holder's property deleted or turned
//! into an accessor (called with the receiver as `this`), a prototype swapped or set to null, a Proxy
//! put into the chain; while a property of that name added ABOVE the holder must not win. Each case
//! warms the site on 50 objects reading 4 prototypes up, then makes one change.
//!
//! Expected values: Chrome for Testing 148.0.7778.216 (`tools/parity_oracle/ic_proto_chain_cases.json`,
//! `js_cases_log.mjs --write`). Runs in `cargo test -p rustkit-js` (CI and the batch).

use rustkit_js::{JsRuntime, JsValue};

#[test]
fn a_warmed_read_site_answers_as_in_chrome_after_each_change_to_the_chain() {
    let data: serde_json::Value = serde_json::from_str(include_str!(
        "../../../tools/parity_oracle/ic_proto_chain_cases.json"
    ))
    .expect("cases");
    let cases = data["cases"].as_array().expect("cases");
    let mut wrong = Vec::new();
    for c in cases {
        let name = c["name"].as_str().unwrap();
        let chrome = c["chrome"].as_str().expect("run js_cases_log.mjs --write");
        let mut rt = JsRuntime::new().unwrap();
        let got = match rt.evaluate_script(c["js"].as_str().unwrap()) {
            Ok(JsValue::String(s)) => s,
            other => format!("{other:?}"),
        };
        if got != chrome {
            wrong.push(format!("{name}:\n  rustkit {got}\n  chrome  {chrome}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} differ\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}
