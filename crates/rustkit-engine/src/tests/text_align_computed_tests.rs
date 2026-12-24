//! `text-align` computes to the keyword it was given: `start` is its initial
//! value, not `left`. `getComputedStyle` reports `direction`, and `start` and
//! `end` lines sit left and right. The answers are Chrome 148's, stored by
//! `declaration_list_log.mjs text_align_cases.json --write`.

use super::*;

#[test]
fn text_align_and_direction_match_chromium() {
    let doc: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/text_align_cases.json")).expect("cases");
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let mut wrong = Vec::new();
    for case in doc["cases"].as_array().expect("cases") {
        let text = |key: &str| case[key].as_str().expect("text");
        assert!(!text("chrome").is_empty(), "no Chromium answer for {}", text("name"));
        let view = engine
            .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
            .expect("view");
        engine.load_html(view, text("html")).expect("load");
        let ours = engine.execute_script(view, &format!("String({})", text("expr"))).expect("script");
        let chrome = format!("String({:?})", text("chrome"));
        if ours != chrome {
            wrong.push(format!("{}: chrome {chrome}, ours {ours}", text("name")));
        }
        engine.destroy_view(view).expect("destroy");
    }
    assert!(wrong.is_empty(), "wrong:\n{}", wrong.join("\n"));
}
