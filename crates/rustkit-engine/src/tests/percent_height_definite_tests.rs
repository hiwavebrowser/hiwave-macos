//! What a percentage `height`, `min-height` or `max-height` is a percentage of: the containing block's definite height
//! (CSS 2.1 §10.5, §10.7), which is the one its own `min-height` and `max-height` leave, and for the children of a flex
//! item in a column the one the flex algorithm gave the item (css-flexbox-1 §9.8).
//!
//! `tools/parity_oracle/percent_height_definite_cases.json` holds the pages and the boxes Chrome for Testing
//! 148.0.7778.216 reports for every element with an id
//! (`grid_flexible_row_log.mjs --file percent_height_definite_cases.json --write`).

use super::*;

/// The expression `grid_flexible_row_log.mjs` evaluates in Chromium
/// (`BOXES_XYWH`).
const BOXES: &str = "Array.prototype.map.call(document.querySelectorAll('[id]'), function (e) {\
    var r = e.getBoundingClientRect();\
    return e.id + ':' + Math.round(r.left) + ':' + Math.round(r.top) + ':' + Math.round(r.width) + ':' + Math.round(r.height);\
    }).join(' ')";

/// Shapes that do not match Chrome yet, each with its reason. A shape listed
/// here that starts to match fails the test, so the list cannot go stale.
const GAPS: &[&str] = &[
    // The item grows to its content first, and its children's percentages are of that height (40, we have 20).
    "column-item-two-children-basis-0-over-height",
    // An item sized by a length as `flex-basis` does not hand that height to its children yet.
    "column-item-basis-px",
    "column-item-two-children-basis-px",
    "column-item-basis-and-tall-sibling",
    "column-flex-item-basis-px",
    "column-row-flex-item-basis-px",
    "basis-0-in-min-height-column",
    "basis-px-tall-calc-child-in-auto-column",
    "basis-px-tall-calc-child-in-min-height-column",
];

#[test]
fn a_percentage_height_is_one_of_the_height_the_parent_ends_with() {
    let data: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../tools/parity_oracle/percent_height_definite_cases.json"
    ))
    .expect("case file");
    let (w, h) = (
        data["viewport"][0].as_u64().unwrap(),
        data["viewport"][1].as_u64().unwrap(),
    );
    let mut wrong = Vec::new();
    let mut gaps_that_pass = Vec::new();
    for case in data["cases"].as_array().expect("cases") {
        let name = case["name"].as_str().unwrap();
        let chrome = case["chrome_boxes"]
            .as_str()
            .expect("pinned chrome boxes");

        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let id = engine
            .create_headless_view(Bounds::new(0, 0, w as u32, h as u32))
            .expect("headless view");
        engine
            .load_html(id, case["html"].as_str().unwrap())
            .expect("load_html");
        let value = engine.execute_script(id, BOXES).expect("script");
        let got = value
            .strip_prefix("String(\"")
            .and_then(|v| v.strip_suffix("\")"))
            .unwrap_or(&value);

        match (got == chrome, GAPS.contains(&name)) {
            (false, false) => wrong.push(format!("{name}\n   engine {got}\n   chrome {chrome}")),
            (true, true) => gaps_that_pass.push(name),
            _ => {}
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert!(
        gaps_that_pass.is_empty(),
        "listed as a gap but matches Chrome now, take it off the list: {gaps_that_pass:?}"
    );
}
