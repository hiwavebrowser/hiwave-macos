//! Pins Chrome 148 global property descriptors and browser missing-global feature detection (`P2-2`, `P3`).

use rustkit_js::{JsRuntime, JsValue};

fn eval_str(rt: &mut JsRuntime, src: &str) -> String {
    match rt.evaluate_script(src).unwrap() {
        JsValue::String(s) => s,
        other => panic!("expected string, got {other:?}"),
    }
}

#[test]
fn global_eval_descriptor_and_feature_detection_match_chrome() {
    let mut rt = JsRuntime::new().unwrap();
    // Chrome 148: `Object.getOwnPropertyDescriptor(globalThis, 'eval')` is
    // `{ writable: true, enumerable: false, configurable: true }`, `eval.length === 1`, `eval.name === 'eval'`.
    let desc = eval_str(
        &mut rt,
        "(function () { \
           var d = Object.getOwnPropertyDescriptor(globalThis, 'eval'); \
           return [typeof d.value, d.writable, d.enumerable, d.configurable, eval.length, eval.name].join('|'); \
         })()",
    );
    assert_eq!(desc, "function|true|false|true|1|eval");

    // Disabled-by-default optional global (`WebAssembly`) must be absent for feature detection, not throw/halt.
    assert_eq!(eval_str(&mut rt, "typeof WebAssembly"), "undefined");
}
