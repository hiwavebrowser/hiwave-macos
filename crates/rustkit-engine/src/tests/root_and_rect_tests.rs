//! `getRootNode()` and `getBoundingClientRect()` ask the engine once and read nothing a page can replace.
//! Expected values are Chrome's (`tools/parity_oracle/root_and_rect_cases.json`, `css_cases_log.mjs`).

use super::*;

const CASES: &str = include_str!("../../../../tools/parity_oracle/root_and_rect_cases.json");

#[test]
fn roots_and_rects_read_as_in_chrome() {
    let file: serde_json::Value = serde_json::from_str(CASES).unwrap();
    assert_eq!(file["chrome"], "148.0.7778.216");
    let mut wrong = Vec::new();
    for case in file["cases"].as_array().unwrap() {
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
        engine.load_html(view, case["html"].as_str().unwrap()).expect("load");
        let out = engine.execute_script(view, case["js"].as_str().unwrap()).expect("script");
        let got = out.strip_prefix("String(\"").and_then(|s| s.strip_suffix("\")")).unwrap_or(&out);
        if got != case["chrome"] {
            wrong.push(format!("{}: chrome {}, engine {got:?}", case["name"], case["chrome"]));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
