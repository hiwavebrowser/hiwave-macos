//! GRID-CONTENT-COLUMNS: columns sized by what is in them (css-grid-1 §12.5, §12.6): the width of
//! a grid that is as wide as its columns (GitHub's card strip, `grid-auto-flow: column` in a
//! `max-content` box), an item that may be narrower than its content (`min-width: 0`), and `auto`
//! columns that share a width.
//!
//! `tools/parity_oracle/grid_content_columns_cases.json` holds the pages and what Chrome for
//! Testing 148.0.7778.216 reports for every element with an id (`id:x:y:width:height`;
//! `grid_flexible_row_log.mjs --file grid_content_columns_cases.json --write`).

use super::*;

const BOXES: &str = "Array.prototype.map.call(document.querySelectorAll('[id]'), function (e) {\
    var r = e.getBoundingClientRect();\
    return e.id + ':' + Math.round(r.left) + ':' + Math.round(r.top) + ':' + Math.round(r.width) + ':' + Math.round(r.height);\
    }).join(' ')";

#[test]
fn columns_sized_by_their_content_are_as_in_chrome() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/grid_content_columns_cases.json")).expect("case file");
    let (w, h) = (data["viewport"][0].as_u64().unwrap(), data["viewport"][1].as_u64().unwrap());
    let cases = data["cases"].as_array().expect("cases");
    let mut wrong = Vec::new();
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let chrome = case["chrome_boxes"].as_str().expect("run grid_flexible_row_log.mjs --write");
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds::new(0, 0, w as u32, h as u32)).expect("headless view");
        engine.load_html(view, case["html"].as_str().unwrap()).expect("load_html");
        let got = engine.execute_script(view, BOXES).expect("script");
        let got = got.trim_start_matches("String(\"").trim_end_matches("\")");
        if got != chrome {
            wrong.push(format!("{name}:\n  rustkit {got}\n  chrome  {chrome}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} wrong\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}
