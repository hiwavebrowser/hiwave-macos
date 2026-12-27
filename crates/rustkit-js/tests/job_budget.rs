use rustkit_js::{JsRuntime, JsRuntimeConfig, JsValue};
use std::time::Duration;

const CHAIN: &str = "var count = 0;
function step() { if (++count < 40) Promise.resolve().then(step); }
Promise.resolve().then(step);";

#[test]
fn configured_budget_applies_to_one_turn() {
    let mut rt = JsRuntime::with_config(JsRuntimeConfig {
        max_job_iterations: 8,
        ..Default::default()
    }).unwrap();
    let error = rt.evaluate_script(CHAIN).unwrap_err();
    assert!(error.to_string().contains("limit"));
    rt.set_max_job_iterations(100);
    rt.evaluate_script("Promise.resolve().then(() => count += 100)").unwrap();
    assert!(matches!(rt.evaluate_script("count").unwrap(), JsValue::Number(108.0)));
    rt.set_max_job_iterations(3);
    assert!(rt.evaluate_script(CHAIN).is_err());
}

#[test]
fn timeout_applies_only_until_cleared() {
    let mut rt = JsRuntime::new().unwrap();
    rt.set_job_timeout(Some(Duration::ZERO));
    let error = rt.evaluate_script(CHAIN).unwrap_err();
    assert!(error.to_string().contains("timeout"));
    rt.set_job_timeout(None);
    rt.evaluate_script("Promise.resolve().then(() => count++)").unwrap();
    assert!(matches!(rt.evaluate_script("count").unwrap(), JsValue::Number(1.0)));
}
