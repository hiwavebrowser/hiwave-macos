//! FLEX-CROSS: `align-items: baseline` (it was `flex-start`), `wrap-reverse` (its lines stacked
//! from the near edge) and an `aspect-ratio` item stretched in a row with a definite height (it
//! was 0 wide).
//!
//! `tools/parity_oracle/flex_cross_align_cases.json` holds the pages and what Chrome for Testing
//! 148.0.7778.216 reports for every element with an id (`id:x:y:width:height`;
//! `grid_flexible_row_log.mjs --file flex_cross_align_cases.json --write`).

use super::*;

const BOXES: &str = "Array.prototype.map.call(document.querySelectorAll('[id]'), function (e) {\
    var r = e.getBoundingClientRect();\
    return e.id + ':' + Math.round(r.left) + ':' + Math.round(r.top) + ':' + Math.round(r.width) + ':' + Math.round(r.height);\
    }).join(' ')";

#[test]
fn flex_lines_and_items_sit_across_the_axis_as_in_chrome() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/flex_cross_align_cases.json")).expect("case file");
    let cases = data["cases"].as_array().expect("cases");
    let mut wrong = Vec::new();
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let chrome = case["chrome_boxes"].as_str().expect("run grid_flexible_row_log.mjs --write");
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
        engine.load_html(view, case["html"].as_str().unwrap()).expect("load_html");
        let got = engine.execute_script(view, BOXES).expect("script");
        let got = got.trim_start_matches("String(\"").trim_end_matches("\")");
        if got != chrome {
            wrong.push(format!("{name}:\n  rustkit {got}\n  chrome  {chrome}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} wrong\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}
