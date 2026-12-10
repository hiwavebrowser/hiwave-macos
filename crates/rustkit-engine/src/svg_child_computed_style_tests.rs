//! SVG-CHILD-COMPUTED-STYLE: getComputedStyle of an inline `<svg>`'s descendants. They have no
//! box (the `<svg>` is one replaced box) and were never styled, so a read gave no font-size and no
//! display at all, even for a class rule; scripts that measure SVG (#1835's `<use>` boxes: `em`
//! lengths, a class-set `display: none`) read nothing. The `<svg>` itself reads `inline` (its box
//! is `inline-block` for layout), and an author's `inline-block` reads as written. Expected lines:
//! docs/diagnostics/2026-12-10/svg_child_computed_style_cft148.txt, `window.report()` of the page
//! beside it in Chrome for Testing 148.0.7778.216
//! (tools/parity_oracle/svg_child_computed_style_log.mjs).

use super::*;

const PAGE: &str = include_str!("../../../docs/diagnostics/2026-12-10/svg_child_computed_style.html");
const CHROME: &str = include_str!("../../../docs/diagnostics/2026-12-10/svg_child_computed_style_cft148.txt");

#[test]
fn svg_descendants_have_their_computed_style() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 })
        .expect("view");
    engine.load_html(view, PAGE).expect("load");
    let got = engine
        .execute_script(view, "JSON.stringify(window.report().split('\\n'))")
        .expect("report");
    let got = got.strip_prefix("String(").and_then(|v| v.strip_suffix(')')).unwrap_or(&got).to_string();
    let got: String = serde_json::from_str(&got).expect("a JSON string");
    let got: Vec<String> = serde_json::from_str(&got).expect("a JSON array");
    let expected: Vec<&str> = CHROME.lines().filter(|l| !l.starts_with('#') && !l.is_empty()).collect();
    assert_eq!(expected.len(), 10, "the Chrome report has 10 lines");
    let wrong: Vec<String> = expected
        .iter()
        .enumerate()
        .filter(|(i, want)| got.get(*i).map(String::as_str) != Some(**want))
        .map(|(i, want)| format!("  {}\n    Chromium: {want}", got.get(i).map(String::as_str).unwrap_or("(missing)")))
        .collect();
    assert!(wrong.is_empty(), "computed styles differ from Chrome 148:\n{}", wrong.join("\n"));
}
