//! A click beside a wrapped link does not land on the link: along every line of the paragraph, the
//! element under the point against Chrome 148 (`tools/parity_oracle/wrapped_link_click_log.mjs`).

use super::*;

const AHEM: &[u8] = include_bytes!("../../../rustkit-text/tests/fixtures/Ahem.ttf");

#[test]
fn a_click_along_a_wrapped_link_lands_as_in_chrome() {
    use base64::Engine as _;
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/wrapped_link_click_cases.json")).unwrap();
    let face = base64::engine::general_purpose::STANDARD.encode(AHEM);
    // Elsewhere than on macOS a letter is half the font size wide, not Ahem's whole.
    let size = if cfg!(target_os = "macos") { "10px/20px Ahem" } else { "20px/20px Ahem" };
    let css = data["css"].as_str().unwrap().replace("10px/20px Ahem", size);
    let cases = data["cases"].as_array().unwrap();
    let mut wrong = Vec::new();
    for case in cases {
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("view");
        let html = format!(
            "<!doctype html><style>@font-face{{font-family:Ahem;src:url(data:font/ttf;base64,{face})}}{css}</style><body>{}",
            case["body"].as_str().unwrap()
        );
        engine.load_html(view, &html).expect("load_html");
        let got = engine.execute_script(view, data["ask"].as_str().unwrap()).expect("ask");
        let got = got.trim_start_matches("String(").trim_end_matches(')').trim_matches('"').to_string();
        let chrome = case["chrome"].as_str().unwrap();
        if got != chrome {
            wrong.push(format!("{}\n  chrome {chrome}\n  here   {got}", case["name"]));
        }
    }
    assert!(wrong.is_empty(), "{} of {} pages wrong\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}
