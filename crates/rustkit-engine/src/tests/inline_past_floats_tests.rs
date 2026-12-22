//! INLINE-PAST-FLOATS: an inline box that does not fit the rest of its line wraps at the line's
//! width also when a float came before it in the formatting context. It was moved whole to the
//! next line and ran out of its block: every long reference of an article with an infobox.
//!
//! `tools/parity_oracle/inline_past_floats_cases.json` holds the pages and what Chrome for Testing
//! 148.0.7778.216 answers to its `expr`: top and height of the blocks, and whether every line is
//! inside (`grid_flexible_row_log.mjs --file inline_past_floats_cases.json --write`).

use super::*;

#[test]
fn a_long_inline_wraps_whatever_floats_came_before_it() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/inline_past_floats_cases.json")).expect("case file");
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
