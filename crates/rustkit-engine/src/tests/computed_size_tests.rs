//! COMPUTED-SIZE: `getComputedStyle().width` and `.height` name the box `box-sizing` names, and
//! are the declared values on a non-replaced inline, where they do not apply. They always gave the content box, so a script that
//! writes back what it read (menus, height animations) shrank a border-box element every time.
//!
//! `tools/parity_oracle/computed_size_cases.json` holds the pages and what Chrome for Testing
//! 148.0.7778.216 answers to its `expr` (`grid_flexible_row_log.mjs --file
//! computed_size_cases.json --write`).

use super::*;

#[test]
fn computed_width_and_height_follow_box_sizing_as_in_chrome() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/computed_size_cases.json")).expect("case file");
    let expr = data["expr"].as_str().expect("expr");
    let cases = data["cases"].as_array().expect("cases");
    let mut wrong = Vec::new();
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let chrome = case["chrome_boxes"].as_str().expect("run grid_flexible_row_log.mjs --write");
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
        engine.load_html(view, case["html"].as_str().unwrap()).expect("load_html");
        let got = engine.execute_script(view, expr).expect("script");
        let got = got.trim_start_matches("String(\"").trim_end_matches("\")");
        if got != chrome {
            wrong.push(format!("{name}:\n  rustkit {got}\n  chrome  {chrome}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} wrong\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

/// What was read, written back, changes nothing.
#[test]
fn a_size_read_and_written_back_keeps_the_box() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
    let html = "<div id=a style='box-sizing:border-box;width:200px;padding:12px;border:2px solid'>text</div>";
    engine.load_html(view, html).expect("load_html");
    let got = engine
        .execute_script(
            view,
            "(function () { var a = document.getElementById('a'), out = [a.offsetWidth + 'x' + a.offsetHeight]; \
             for (var i = 0; i < 3; i++) { var s = getComputedStyle(a); a.style.width = s.width; a.style.height = s.height; \
             out.push(a.offsetWidth + 'x' + a.offsetHeight); } return out.every(function (v) { return v === out[0]; }) + ' ' + out; })()",
        )
        .expect("script");
    assert!(got.contains("true 200x"), "{got}");
}
