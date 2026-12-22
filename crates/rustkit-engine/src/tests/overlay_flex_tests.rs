//! OVERLAY-FLEX: a flex box between two insets has a definite height (CSS 2.1 §10.6.4), and its
//! items are aligned in it: `inset: 0; display: flex; align-items: center` centres a dialog.
//!
//! `tools/parity_oracle/overlay_flex_cases.json` holds the pages and what Chrome for Testing
//! 148.0.7778.216 reports for every element with an id (`id:x:y:width:height`;
//! `grid_flexible_row_log.mjs --file overlay_flex_cases.json --write`).

use super::*;
use rustkit_layout::layout_memo::{set_memo_min_subtree, set_memo_mode, MemoMode};

const BOXES: &str = "Array.prototype.map.call(document.querySelectorAll('[id]'), function (e) {\
    var r = e.getBoundingClientRect();\
    return e.id + ':' + Math.round(r.left) + ':' + Math.round(r.top) + ':' + Math.round(r.width) + ':' + Math.round(r.height);\
    }).join(' ')";

#[test]
fn an_overlays_items_are_aligned_in_the_whole_layer_as_in_chrome() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/overlay_flex_cases.json")).expect("case file");
    let cases = data["cases"].as_array().expect("cases");
    let mut wrong = Vec::new();
    // Verify mode also lays out again what the memo would have restored, and compares.
    for mode in [MemoMode::Verify, MemoMode::On] {
        set_memo_mode(Some(mode));
        set_memo_min_subtree(Some(1));
        for case in cases {
            let name = case["name"].as_str().unwrap();
            let chrome = case["chrome_boxes"].as_str().expect("run grid_flexible_row_log.mjs --write");
            let mut engine = Engine::new(EngineConfig::default()).expect("engine");
            let view = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
            engine.load_html(view, case["html"].as_str().unwrap()).expect("load_html");
            let got = engine.execute_script(view, BOXES).expect("script");
            let got = got.trim_start_matches("String(\"").trim_end_matches("\")");
            if got != chrome {
                wrong.push(format!("{name} ({mode:?}):\n  rustkit {got}\n  chrome  {chrome}"));
            }
        }
    }
    set_memo_mode(None);
    set_memo_min_subtree(None);
    assert!(wrong.is_empty(), "{} of {} wrong\n{}", wrong.len(), 2 * cases.len(), wrong.join("\n"));
}
