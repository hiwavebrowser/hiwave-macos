//! The message at an invalid control (validity_bubble.rs), through the engine's user-input entry points, and
//! what a report does to the page (events, focus, scrolling) as in Chrome for Testing 148.0.7778.216
//! (docs/diagnostics/2026-12-21/form_report.html, form_report_cft148.json).

use super::*;

const PAGE: &str = r#"<!DOCTYPE html><html><body style="margin:0;height:3000px">
<form id="f"><input id="a" type="email" required style="position:absolute;left:10px;top:10px;width:150px;height:20px;margin:0">
<button id="go" style="position:absolute;left:10px;top:100px;width:100px;height:30px">Go</button></form>
<input id="other" style="position:absolute;left:400px;top:10px;width:100px;height:20px">
<script>var sent = 0; f.onsubmit = function (e) { sent++; e.preventDefault(); };</script></body></html>"#;

const REPORT: &str = include_str!("../../../../docs/diagnostics/2026-12-21/form_report.html");
const CHROME: &str = include_str!("../../../../docs/diagnostics/2026-12-21/form_report_cft148.json");

fn page(html: &str) -> Option<(Engine, EngineViewId)> {
    let mut engine = match Engine::new(EngineConfig::default()) {
        Ok(engine) => engine,
        Err(e) => {
            eprintln!("Skipping test: no engine ({e:?})");
            return None;
        }
    };
    let id = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
    engine.load_html(id, html).expect("load_html");
    Some((engine, id))
}

fn click(engine: &mut Engine, id: EngineViewId, x: f32, y: f32) {
    engine.mouse_down_at_point(id, x, y);
    engine.click_at_point(id, x, y);
}

/// The text the bubble shows, its lines joined; empty when there is none.
fn shown(engine: &Engine, id: EngineViewId) -> String {
    let view = &engine.views[&id];
    let list = view.display_list.clone().expect("display list");
    let from = list.commands.len() - view.lay.select_popup_painted.get();
    let lines = list.commands.iter().skip(from).filter_map(|c| match c {
        rustkit_layout::DisplayCommand::Text { text, .. } if text != "!" => Some(text.clone()),
        _ => None,
    });
    lines.collect::<Vec<_>>().join(" ")
}

#[test]
fn a_stopped_submission_says_why_and_follows_the_typing() {
    let Some((mut engine, id)) = page(PAGE) else { return };
    click(&mut engine, id, 50.0, 115.0);
    assert_eq!(shown(&engine, id), "Please fill out this field.");
    engine.handle_text_key(id, 0x58, "x", false, false, false);
    assert_eq!(shown(&engine, id), "Please include an '@' in the email address. 'x' is missing an '@'.");
    for key in ["@", "y"] {
        engine.handle_text_key(id, 0, key, false, false, false);
    }
    assert_eq!(shown(&engine, id), "", "it is valid now");
    click(&mut engine, id, 50.0, 115.0);
    assert_eq!(engine.execute_script(id, "String(sent)").unwrap(), "String(\"1\")");
    assert_eq!(shown(&engine, id), "");
}

#[test]
fn it_goes_when_the_focus_does_and_when_its_time_is_up() {
    let Some((mut engine, id)) = page(PAGE) else { return };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    engine.execute_script(id, "f.reportValidity()").unwrap();
    assert_eq!(shown(&engine, id), "Please fill out this field.");
    engine.relayout(id).unwrap();
    assert_eq!(shown(&engine, id), "Please fill out this field.", "a relayout keeps it");
    click(&mut engine, id, 450.0, 20.0);
    rt.block_on(engine.pump_live(id, 16));
    assert_eq!(shown(&engine, id), "");

    engine.execute_script(id, "f.reportValidity()").unwrap();
    assert_ne!(shown(&engine, id), "");
    std::thread::sleep(std::time::Duration::from_millis(5100));
    rt.block_on(engine.pump_live(id, 16));
    assert_eq!(shown(&engine, id), "");
}

#[test]
fn a_report_focuses_and_scrolls_as_in_chrome() {
    let Some((mut engine, id)) = page(REPORT) else { return };
    let got = engine.execute_script(id, "run().join('\\n')").unwrap();
    let got = got.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&got).replace("\\n", "\n");
    let chrome: serde_json::Value = serde_json::from_str(CHROME).unwrap();
    let want: Vec<&str> = chrome["log"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
    assert_eq!(got.lines().collect::<Vec<_>>(), want);
}
