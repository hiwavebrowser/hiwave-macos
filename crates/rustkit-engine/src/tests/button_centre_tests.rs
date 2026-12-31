//! A `<button>` with elements in it has them in the middle of its height. Expected values are Chrome's
//! (`tools/parity_oracle/button_centre_cases.json`, `css_cases_log.mjs`).

use super::*;

const CASES: &str = include_str!("../../../../tools/parity_oracle/button_centre_cases.json");

/// The same words, and numbers no further apart than a text measured with another font of the same name.
fn alike(got: &str, chrome: &str) -> bool {
    let parts = |s: &str| s.split([' ', ':', ',']).map(str::to_owned).collect::<Vec<_>>();
    let (got, chrome) = (parts(got), parts(chrome));
    got.len() == chrome.len()
        && got.iter().zip(&chrome).all(|(g, c)| match (g.parse::<f32>(), c.parse::<f32>()) {
            (Ok(g), Ok(c)) => (g - c).abs() < 0.6,
            _ => g == c,
        })
}

#[test]
fn a_button_centres_its_content_as_in_chrome() {
    let file: serde_json::Value = serde_json::from_str(CASES).unwrap();
    assert_eq!(file["chrome"], "148.0.7778.216");
    let mut wrong = Vec::new();
    for case in file["cases"].as_array().unwrap() {
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
        engine.load_html(view, case["html"].as_str().unwrap()).expect("load");
        let out = engine.execute_script(view, case["js"].as_str().unwrap()).expect("script");
        let got = out.strip_prefix("String(\"").and_then(|s| s.strip_suffix("\")")).unwrap_or(&out);
        let chrome = case["chrome"].as_str().unwrap();
        if !alike(got, chrome) {
            wrong.push(format!("{}\n  chrome {chrome}\n  engine {got}", case["name"]));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
