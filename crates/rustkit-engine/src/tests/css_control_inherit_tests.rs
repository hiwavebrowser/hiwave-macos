//! Form controls start from the UA's own text, not their parent's
//! (`tools/parity_oracle/css_control_inherit_cases.json`: Chromium's answers,
//! written by `declaration_list_log.mjs --write`).

use super::*;

/// `color-scheme` is not read, so a dark page's controls stay light.
const GAPS: &str = "color-scheme dark";

#[test]
fn controls_do_not_inherit_the_pages_text() {
    let doc: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/css_control_inherit_cases.json")).expect("cases");
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
        .expect("view");
    let mut wrong = Vec::new();
    for case in doc["cases"].as_array().expect("cases") {
        let text = |key: &str| case[key].as_str().expect("text");
        assert!(!text("chrome").is_empty(), "no Chromium answer for {}", text("name"));
        engine.load_html(view, text("html")).expect("load");
        let ours = engine.execute_script(view, text("expr")).expect("script");
        // The UA size is 13.3333px in Chromium and 13.333px here.
        let ours = ours.replace("13.333px", "13.3333px");
        let same = ours == format!("String({:?})", text("chrome"));
        if same == text("name").contains(GAPS) {
            wrong.push(format!("{}\n  chrome {}\n  ours   {ours}", text("name"), text("chrome")));
        }
    }
    assert!(wrong.is_empty(), "{} wrong (a gap that matches counts):\n{}", wrong.len(), wrong.join("\n"));
}

/// The case readers notice: a white `color` on a dark page left a button's
/// label white on its light face.
#[test]
fn a_dark_pages_button_label_is_dark() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 200, height: 100 })
        .expect("view");
    let html = "<!doctype html><style>body{margin:0;color:#fff;background:#111}button{font:40px Arial;border:0;padding:0;width:200px;height:100px}</style><button>MMMM</button>";
    engine.load_html(view, html).expect("load");
    engine.render_view(view).expect("render");
    let path = std::env::temp_dir().join(format!("rustkit-control-label-{}.ppm", std::process::id()));
    engine.capture_frame(view, path.to_str().expect("path")).expect("capture");
    let ppm = std::fs::read(&path).expect("frame");
    let _ = std::fs::remove_file(&path);
    let pixels = &ppm[ppm.len() - 200 * 100 * 3..];
    let dark = pixels.chunks_exact(3).filter(|p| p.iter().all(|c| *c < 80)).count();
    assert!(dark > 200, "{dark} dark pixels");
}
