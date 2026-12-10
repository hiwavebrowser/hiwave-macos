//! C2X-SVG-USE-BOX (census2x svg-use-load / svg-use-script BREAK: "sentinel c2x-u0 drawn: expected
//! > 0 x > 0, got 0 x 0"): a `<use>` had no box for script, so its `getBBox()` and
//! `getBoundingClientRect()` were 0x0. Chrome's box is the target's: a symbol's viewBox mapped onto
//! the use's width/height (100% by default), moved by the use's x/y; `getBBox()` leaves the use's
//! own transform out and the client rect counts it. Expected lines:
//! docs/diagnostics/2026-12-10/svg_use_box_cft148.txt, `window.report()` of the page beside it in
//! Chrome for Testing 148.0.7778.216 (tools/parity_oracle/svg_use_box_log.mjs).

use super::*;

const PAGE: &str = include_str!("../../../docs/diagnostics/2026-12-10/svg_use_box.html");
const CHROME: &str = include_str!("../../../docs/diagnostics/2026-12-10/svg_use_box_cft148.txt");

#[test]
fn a_use_has_its_targets_box() {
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
    assert_eq!(expected.len(), 7, "the Chrome report has 7 lines");
    let wrong: Vec<String> = expected
        .iter()
        .enumerate()
        .filter(|(i, want)| got.get(*i).map(String::as_str) != Some(**want))
        .map(|(i, want)| format!("  {}\n    Chromium: {want}", got.get(i).map(String::as_str).unwrap_or("(missing)")))
        .collect();
    assert!(wrong.is_empty(), "use boxes differ from Chrome 148:\n{}", wrong.join("\n"));
}
