//! A `<video>` with no media yet (300x150, no natural ratio) as a flex item: growing, shrinking or
//! stretching it across the row's or column's width leaves it 150 tall. The page's own `aspect-ratio`
//! does set its height. The same for `<audio controls>` (54 tall).
//!
//! `tools/parity_oracle/flex_video_cases.json` holds the pages and what Chrome for Testing
//! 148.0.7778.216 reports (`grid_flexible_row_log.mjs --file flex_video_cases.json --write`).

use super::*;

/// `BOXES_XYWH` in `grid_flexible_row_log.mjs`.
const BOXES: &str = "Array.prototype.map.call(document.querySelectorAll('[id]'), function (e) {\
    var r = e.getBoundingClientRect();\
    return e.id + ':' + Math.round(r.left) + ':' + Math.round(r.top) + ':' + Math.round(r.width) + ':' + Math.round(r.height);\
    }).join(' ')";

fn check(keep: impl Fn(&str) -> bool) {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/flex_video_cases.json")).expect("case file");
    let (w, h) = (data["viewport"][0].as_u64().unwrap(), data["viewport"][1].as_u64().unwrap());
    let mut wrong = Vec::new();
    let mut seen = 0;
    for case in data["cases"].as_array().expect("cases") {
        let name = case["name"].as_str().unwrap();
        if !keep(name) {
            continue;
        }
        seen += 1;
        let chrome = case["chrome_boxes"].as_str().expect("run grid_flexible_row_log.mjs --write");
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let id = engine.create_headless_view(Bounds::new(0, 0, w as u32, h as u32)).expect("headless view");
        engine.load_html(id, case["html"].as_str().unwrap()).expect("load_html");
        let got = engine.execute_script(id, BOXES).expect("script");
        let got = got.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&got).to_string();
        // A page known to differ keeps its value here; once it changes, this says so.
        let known = case["known_difference"]["hiwave_boxes"].as_str();
        if got != known.unwrap_or(chrome) {
            wrong.push(format!("{name}:\n  rustkit {got}\n  chrome  {chrome}"));
        }
    }
    assert!(seen > 0);
    assert!(wrong.is_empty(), "{} of {seen}:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn a_video_without_media_keeps_its_height_in_a_flex_box() {
    check(|name| !name.contains("ratio"));
}

#[test]
fn a_video_in_a_flex_box_takes_its_height_from_the_pages_aspect_ratio() {
    check(|name| name.contains("ratio"));
}
