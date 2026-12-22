//! PCT-CLAMPED: a percentage height is of the parent's height after its `min-height` and
//! `max-height` (CSS 2.1 §10.5, §10.7), and a percentage limit is of the containing block's
//! height, not of the viewport's.
//!
//! `tools/parity_oracle/percent_height_clamped_cases.json` holds the pages and the heights of the
//! child and its parent in Chrome for Testing 148.0.7778.216 (`percent_height_clamped_log.mjs`).

use super::*;

/// Cases that still differ, each with the reason.
const KNOWN: &[(&str, &str)] =
    &[("abspos: percent min of auto", "a re-anchor does not resolve a percentage limit again when the height is a length")];

#[test]
fn a_percentage_child_takes_its_parents_clamped_height() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/percent_height_clamped_cases.json")).expect("case file");
    let cases = data["cases"].as_array().expect("cases");
    let mut wrong = Vec::new();
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let chrome = format!("{},{}", case["expect"][0], case["expect"][1]);
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds::new(0, 0, 1280, 800)).expect("headless view");
        engine.load_html(view, case["html"].as_str().unwrap()).expect("load_html");
        let got = engine
            .execute_script(
                view,
                "(function () { var k = document.getElementById('k'); return [k, k.parentNode].map(function (e) { \
                 return Math.round(e.getBoundingClientRect().height); }).join(','); })()",
            )
            .expect("script");
        let got = got.trim_start_matches("String(\"").trim_end_matches("\")");
        if (got == chrome) == KNOWN.iter().any(|(n, _)| *n == name) {
            wrong.push(format!("{name}: rustkit {got} chrome {chrome}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} wrong\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}
