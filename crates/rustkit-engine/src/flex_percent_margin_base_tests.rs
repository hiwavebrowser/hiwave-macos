//! FLEX-PERCENT-MARGIN-BASE: a flex item's percentage margins, all four,
//! resolve against the inline size (width) of its containing block, the
//! flex container's content box (css-flexbox-1 §4.2, CSS 2.1 §8.3), in a
//! row or a column alike. `create_flex_item` resolved the main-axis pair
//! against the container's main size and the cross-axis pair against its
//! cross size. That was right for a row's left and right margins only: a
//! row's `margin-top: 10%` in a 600px-wide, 100px-tall container was 7
//! where Chrome 148 has 60, and a column's was 10 (10% of the height).
//!
//! Expected numbers: Chrome for Testing 148, headless,
//! `getBoundingClientRect` of `#o` (x, y, width, height), rounded.

use super::*;

const CASES: &[(&str, &str, &str)] = &[
    ("col-margin-top", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='display:flex;flex-direction:column;height:100px'><div id=o style='height:10px;margin-top:10%'></div></div></div></body>"#, "0,60,600,10"),
    ("row-margin-top", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='display:flex;height:100px'><div id=o style='width:10px;height:10px;margin-top:10%'></div></div></div></body>"#, "0,60,10,10"),
    ("row-margin-top-auto-height", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='display:flex'><div id=o style='width:10px;height:10px;margin-top:5%'></div></div></div></body>"#, "0,30,10,10"),
    ("col-margin-bottom-sib", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='display:flex;flex-direction:column'><div style='height:10px;margin-bottom:5%'></div><div id=o style='height:10px'></div></div></div></body>"#, "0,40,600,10"),
    ("col-margin-left", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='display:flex;flex-direction:column;align-items:flex-start'><div id=o style='width:10px;height:10px;margin-left:10%'></div></div></div></body>"#, "60,0,10,10"),
    ("row-margin-left", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='display:flex'><div id=o style='width:10px;height:10px;margin-left:10%'></div></div></div></body>"#, "60,0,10,10"),
    ("row-calc-margin", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='display:flex;height:50px'><div id=o style='width:10px;height:10px;margin-top:calc(5% + 2px)'></div></div></div></body>"#, "0,32,10,10"),
    ("row-padded-container", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='display:flex;padding:0 50px;height:40px'><div id=o style='width:10px;height:10px;margin-top:10%'></div></div></div></body>"#, "50,50,10,10"),
    ("row-wrap-two-lines", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='display:flex;flex-wrap:wrap;width:300px'><div style='width:200px;height:10px'></div><div id=o style='width:200px;height:10px;margin-top:10%'></div></div></div></body>"#, "0,40,200,10"),
    ("col-fixed-width-container", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='display:flex;flex-direction:column;width:200px;height:400px'><div id=o style='height:10px;margin-top:25%'></div></div></div></body>"#, "0,50,200,10"),
];

#[test]
fn a_flex_item_percent_margin_is_a_share_of_the_container_width() {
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
