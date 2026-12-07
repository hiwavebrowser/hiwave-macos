//! ABSPOS-PERCENT-WIDTH-BASE: an absolutely positioned box's percentage
//! `width`, `min-width` and `max-width` resolve against its containing
//! block's width, the positioned ancestor's PADDING box (CSS 2.1 §10.1,
//! §10.3.7). The engine resolved them against the box it was laid out in:
//! the parent's content box, or a non-positioned parent. workspace.google's
//! outlined field drew its `width: 100%` outline 328 wide in a 360px field
//! (16px padding each side), its floating label's `max-width: calc(100% -
//! 32px)` clipped "Business name" to "Busine...", and shopify's `w-full`
//! mega-menu panel took its 92px `li`'s width instead of the header's 1280.
//!
//! Expected numbers: Chrome for Testing 148.0.7778.216, headless, an
//! 800x600 view, `getBoundingClientRect` of `#o` (x, y, width, height),
//! rounded. The positioned box is 328 wide with 16px padding each side: a
//! 360px padding box.

use super::*;

const CASES: &[(&str, &str, &str)] = &[
    ("padding-box", r#"<!doctype html><body style='margin:0'><div style='position:relative;width:328px;padding:0 16px;height:100px;margin:10px'><div id=o style='position:absolute;top:0;left:0;width:100%;height:5px'></div></div></body>"#, "10,10,360,5"),
    ("static-block-half", r#"<!doctype html><body style='margin:0'><div style='position:relative;width:328px;padding:0 16px;height:100px;margin:10px'><div style='margin-left:12px;width:82px;height:56px'><div id=o style='position:absolute;top:0;left:0;width:50%;height:5px'></div></div></div></body>"#, "10,10,180,5"),
    ("max-width-calc", r#"<!doctype html><body style='margin:0'><div style='position:relative;width:328px;padding:0 16px;height:100px;margin:10px'><div style='margin-left:12px;width:82px;height:56px'><div id=o style='position:absolute;top:0;left:16px;max-width:calc(100% - 32px);line-height:0'><span style='display:inline-block;width:300px;height:10px'></span></div></div></div></body>"#, "26,10,300,10"),
    ("height-follows", r#"<!doctype html><body style='margin:0'><div style='position:relative;width:328px;padding:0 16px;height:100px;margin:10px'><div style='margin-left:12px;width:82px;height:56px'><div id=o style='position:absolute;top:0;left:0;width:70%;line-height:0'><span style='display:inline-block;width:100px;height:10px;vertical-align:top'></span><span style='display:inline-block;width:100px;height:10px;vertical-align:top'></span><span style='display:inline-block;width:100px;height:10px;vertical-align:top'></span></div></div></div></body>"#, "10,10,252,20"),
    ("flex-outline", r#"<!doctype html><body style='margin:0'><div style='position:relative;width:328px;padding:0 16px;height:100px;margin:10px'><div style='display:flex;align-items:center;height:56px'><span id=o style='position:absolute;top:0;left:0;width:100%;height:100%;display:flex'><span style='display:block;flex:1'></span></span><div style='height:24px;width:100px'></div></div></div></body>"#, "10,10,360,100"),
    ("calc-width", r#"<!doctype html><body style='margin:0'><div style='position:relative;width:328px;padding:0 16px;height:100px;margin:10px'><div id=o style='position:absolute;top:0;left:0;width:calc(50% + 10px);height:5px'></div></div></body>"#, "10,10,190,5"),
];

#[test]
fn an_abspos_percent_width_resolves_against_the_padding_box() {
    let mut wrong = Vec::new();
    for (name, html, chrome) in CASES {
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine
            .create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 })
            .expect("view");
        engine.load_html(view, html).expect("load");
        let got = engine
            .execute_script(
                view,
                "(function () { var r = document.getElementById('o').getBoundingClientRect(); \
                 return String([r.x, r.y, r.width, r.height].map(Math.round).join(',')); })()",
            )
            .expect("script");
        let got = got.trim_start_matches("String(\"").trim_end_matches("\")").to_string();
        if got != *chrome {
            wrong.push(format!("{name}: chrome {chrome} here {got}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
