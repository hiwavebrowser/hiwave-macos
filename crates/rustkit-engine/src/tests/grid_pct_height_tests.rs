//! A child at `height: 100%` inside a grid item whose row is sized by its
//! content. GitHub's header panels put a flex column (`Group__`) at
//! `height: 100%` in a padded grid cell; Chrome 148 sizes the row from the
//! content and then fills it, we sized the panels 306 / 178 / 250 / 274 px
//! high against Chrome's 415.5 / 331.8 / 313.6 / 401.3.
//!
//! `tools/parity_oracle/grid_pct_height_cases.json` holds the pages and the
//! pinned Chromium's box for every element with an id
//! (`grid_flexible_row_log.mjs --file grid_pct_height_cases.json --write`).
//! Run by the rustkit-engine suite (headless).

use super::*;

/// The expression `grid_flexible_row_log.mjs` evaluates (`BOXES_XYWH`).
const BOXES: &str = "Array.prototype.map.call(document.querySelectorAll('[id]'), function (e) {\
    var r = e.getBoundingClientRect();\
    return e.id + ':' + Math.round(r.left) + ':' + Math.round(r.top) + ':' + Math.round(r.width) + ':' + Math.round(r.height);\
    }).join(' ')";

#[test]
fn a_percent_height_child_of_a_grid_item_lets_the_row_grow_as_in_chrome() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/grid_pct_height_cases.json")).expect("case file");
    let (w, h) = (data["viewport"][0].as_u64().unwrap(), data["viewport"][1].as_u64().unwrap());
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, w as u32, h as u32)).expect("headless view");
    let mut wrong = Vec::new();
    for case in data["cases"].as_array().expect("cases") {
        let name = case["name"].as_str().unwrap();
        let chrome = case["chrome_boxes"].as_str().expect("run grid_flexible_row_log.mjs --write");
        engine.load_html(id, case["html"].as_str().unwrap()).expect("load_html");
        let value = engine.execute_script(id, BOXES).expect("script");
        let got = value.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&value);
        if got != chrome {
            wrong.push(format!("{name}\n   engine {got}\n   chrome {chrome}"));
        }
    }
    assert!(wrong.is_empty(), "{} of the pages differ from Chrome:\n{}", wrong.len(), wrong.join("\n"));
}
