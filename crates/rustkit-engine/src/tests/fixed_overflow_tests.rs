//! FIXED-OVERFLOW: a `position: fixed` box is not overflow of the page or of a scroller it sits
//! in (netflix's page read 1466 wide in a 1280 window, from a badge parked at the right edge).
//!
//! `tools/parity_oracle/fixed_overflow_cases.json` holds the pages and what Chrome for Testing
//! 148.0.7778.216 answers to its `expr`, `scrollWidth x scrollHeight` of the root, the body and
//! `#p` (`grid_flexible_row_log.mjs --file fixed_overflow_cases.json --write`).

use super::*;

#[test]
fn a_fixed_box_does_not_widen_what_it_sits_in() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/fixed_overflow_cases.json")).expect("case file");
    let expr = data["expr"].as_str().expect("expr");
    let cases = data["cases"].as_array().expect("cases");
    let mut wrong = Vec::new();
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let chrome = case["chrome_boxes"].as_str().expect("run grid_flexible_row_log.mjs --write");
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
        engine.load_html(view, case["html"].as_str().unwrap()).expect("load_html");
        let got = engine.execute_script(view, expr).expect("script");
        let got = got.trim_start_matches("String(\"").trim_end_matches("\")");
        if got != chrome {
            wrong.push(format!("{name}:\n  rustkit {got}\n  chrome  {chrome}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} wrong\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}
