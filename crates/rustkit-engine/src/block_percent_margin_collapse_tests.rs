//! BLOCK-PERCENT-MARGIN-COLLAPSE: a percentage `margin-top` resolves
//! against the width of the box's OWN containing block, even when it
//! collapses through its parents' top edges (CSS 2.1 §8.3, §8.3.1). The
//! collapse chain resolved every margin in it against the width of the box
//! at the top of the chain, so a first child's `margin-top: 10%` in a 600px
//! div, collapsing through it into the body of an 800px view, came out 80
//! (Chrome 148: 60).
//!
//! Expected numbers: Chrome for Testing 148, headless, an 800x600 view,
//! `getBoundingClientRect` of `#o` (x, y, width, height), rounded.

use super::*;

const CASES: &[(&str, &str, &str)] = &[
    ("through-px-parent", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div id=o style='height:10px;margin-top:10%'></div></div></body>"#, "0,60,600,10"),
    ("through-two-levels", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='width:400px'><div id=o style='height:10px;margin-top:10%'></div></div></div></body>"#, "0,40,400,10"),
    ("through-auto-with-margins", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='margin:0 50px'><div id=o style='height:10px;margin-top:10%'></div></div></div></body>"#, "50,50,500,10"),
    ("through-auto-with-padding", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='padding:0 100px'><div id=o style='height:10px;margin-top:10%'></div></div></div></body>"#, "100,40,400,10"),
    ("through-percent-width", r#"<!doctype html><body style='margin:0'><div style='width:50%'><div id=o style='height:10px;margin-top:10%'></div></div></body>"#, "0,40,400,10"),
    ("through-border-box", r#"<!doctype html><body style='margin:0'><div style='width:600px;padding:0 50px;box-sizing:border-box'><div id=o style='height:10px;margin-top:10%'></div></div></body>"#, "50,50,500,10"),
    ("parent-also-percent", r#"<!doctype html><body style='margin:0'><div style='width:600px;margin-top:5%'><div id=o style='height:10px;margin-top:10%'></div></div></body>"#, "0,60,600,10"),
    ("empty-sibling-percent", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='margin-top:5%;margin-bottom:5%'></div><div id=o style='height:10px;margin-top:10%'></div></div></body>"#, "0,60,600,10"),
    ("in-padded-container", r#"<!doctype html><body style='margin:0'><div style='padding-top:1px'><div style='width:600px'><div id=o style='height:10px;margin-top:10%'></div></div></div></body>"#, "0,61,600,10"),
    ("no-collapse", r#"<!doctype html><body style='margin:0'><div style='width:600px;padding-top:1px'><div id=o style='height:10px;margin-top:10%'></div></div></body>"#, "0,61,600,10"),
];

#[test]
fn a_percent_margin_collapsing_through_a_parent_keeps_its_own_base() {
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
