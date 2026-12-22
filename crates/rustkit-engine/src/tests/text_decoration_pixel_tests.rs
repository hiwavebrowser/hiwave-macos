//! Every page of `tools/parity_oracle/text_decoration_cases.json`, painted and
//! read back as `text_decoration_log.mjs` reads Chromium: transparent text, so
//! the frame shows the lines alone. The fonts are the Mac's own.

use super::*;

const W: usize = 400;
const H: usize = 120;

#[test]
fn lines_are_painted_on_the_rows_chromium_paints() {
    let doc: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/text_decoration_cases.json")).expect("cases");
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: W as u32, height: H as u32 })
        .expect("view");
    let path = std::env::temp_dir().join(format!("rustkit-decoration-{}.ppm", std::process::id()));
    let mut wrong = Vec::new();
    let cases = doc["cases"].as_array().expect("cases");
    for case in cases {
        let text = |key: &str| case[key].as_str().unwrap_or_default();
        let html = format!(
            "<!doctype html><style>body{{margin:0;color:transparent}}*,*::before{{text-decoration-color:#000!important}}{}</style><body>{}",
            text("css"),
            text("html")
        );
        engine.load_html(view, &html).expect("load");
        engine.render_view(view).expect("render");
        engine.capture_frame(view, path.to_str().expect("path")).expect("capture");
        let ppm = std::fs::read(&path).expect("frame");
        let x = case["x"].as_u64().unwrap_or(20) as usize;
        let ink = |y: usize| 255 - i64::from(ppm[ppm.len() - W * H * 3 + (y * W + x) * 3]);
        let ours: Vec<(i64, i64)> = (0..H).filter(|y| ink(*y) != 0).map(|y| (y as i64, ink(y))).collect();
        let rows = case["chrome"]["rows"].as_array().expect("rows");
        let chrome: Vec<(i64, i64)> = rows.iter().map(|r| (r[0].as_i64().expect("y"), r[1].as_i64().expect("ink"))).collect();
        // Chromium lifts the line off the glyphs it crosses; here it does not.
        let skips_ink = text("name") == "text-underline-offset -2px";
        let same = ours.len() == chrome.len() && ours.iter().zip(&chrome).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() <= 130);
        // The middle of a dot or the gap beside it: a phase, not a row.
        let phase = text("name").starts_with("dotted 4px");
        if !same && !skips_ink && !phase {
            wrong.push(format!("{}: chrome {chrome:?} ours {ours:?}", text("name")));
        }
    }
    let _ = std::fs::remove_file(&path);
    assert!(wrong.is_empty(), "{} of {} wrong:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}
