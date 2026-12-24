//! `round()`, `mod()` and `rem()` (css-values-4 §10.3) as lengths. Every declaration that used one was dropped: cnn.com's
//! story cards, `width: round(down, var(--card-width), 1px)`, took the width of their text instead of a fifth of the row.
//!
//! `tools/parity_oracle/css_round_cases.json` holds the pages and what Chrome for Testing 148.0.7778.216 computes for each
//! (`css_round_log.mjs --write`).

use super::*;

/// Pages that differ and why. One that starts to match fails the test.
const GAPS: &[(&str, &str)] =
    &[("line-height", "line-height takes no math that depends on the font size, `max(1em, 10px)` neither")];

/// A computed length as pixels; Chrome keeps layout lengths in 1/64 px, so two within that are the same.
fn px(value: &str) -> Option<f32> {
    value.strip_suffix("px")?.parse().ok()
}

#[test]
fn stepped_values_compute_what_chrome_computes() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/css_round_cases.json")).expect("case file");
    let (w, h) = (data["viewport"][0].as_u64().unwrap() as u32, data["viewport"][1].as_u64().unwrap() as u32);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, w, h)).expect("headless view");
    let mut differ = Vec::new();
    for case in data["cases"].as_array().expect("cases") {
        let text = |key: &str| case[key].as_str().unwrap_or("");
        let html = format!(
            "<!doctype html><style>body{{margin:0}}#t{{width:9px;height:9px}}{}</style><div id=\"t\"></div>",
            text("css")
        );
        engine.load_html(id, &html).expect("load_html");
        let read = format!("getComputedStyle(document.getElementById('t')).getPropertyValue('{}')", text("read"));
        let raw = engine.execute_script(id, &read).expect("script");
        let got = raw.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&raw);
        let want = text("expect");
        let same = got == want || matches!((px(got), px(want)), (Some(a), Some(b)) if (a - b).abs() <= 1.0 / 64.0);
        if same == GAPS.iter().any(|(gap, _)| *gap == text("name")) {
            differ.push(format!("{}: {}\n    got  {got}\n    want {want}", text("name"), text("css")));
        }
    }
    assert!(differ.is_empty(), "{} pages differ from Chrome 148:\n{}", differ.len(), differ.join("\n"));
}
