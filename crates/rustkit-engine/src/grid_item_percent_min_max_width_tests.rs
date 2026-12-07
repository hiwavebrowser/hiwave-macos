//! GRID-ITEM-PERCENT-MIN-MAX-WIDTH: a grid item's percentage `min-width`
//! and `max-width` are shares of its grid area's width (css-grid-1 §6.5,
//! CSS 2.1 §10.4), and they bound the item like length ones do. The grid
//! pass read only bounds that need no base, so `max-width: 50%` on an item
//! in a 200px column left it 200 wide (Chrome 148: 100), for block, flex
//! and grid items alike; `min-width: 50%` did not raise a 20px item.
//!
//! Expected numbers: Chrome for Testing 148, headless,
//! `getBoundingClientRect` of `#o` (x, y, width, height), rounded.

use super::*;

const CASES: &[(&str, &str, &str)] = &[
    ("flex-maxw-pct", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='display:grid;grid-template-columns:200px 100px'><div id=o style='display:flex;max-width:50%;height:10px'></div></div></div></body>"#, "0,0,100,10"),
    ("flex-maxw-px", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='display:grid;grid-template-columns:200px 100px'><div id=o style='display:flex;max-width:80px;height:10px'></div></div></div></body>"#, "0,0,80,10"),
    ("block-maxw-pct", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='display:grid;grid-template-columns:200px 100px'><div id=o style='max-width:50%;height:10px'></div></div></div></body>"#, "0,0,100,10"),
    ("grid-maxw-pct", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='display:grid;grid-template-columns:200px 100px'><div id=o style='display:grid;max-width:50%;height:10px'></div></div></div></body>"#, "0,0,100,10"),
    ("flex-maxw-calc", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='display:grid;grid-template-columns:200px 100px'><div id=o style='display:flex;max-width:calc(50% - 10px);height:10px'></div></div></div></body>"#, "0,0,90,10"),
    ("flex-maxw-pct-content", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='display:grid;grid-template-columns:200px 100px'><div id=o style='display:flex;max-width:50%'><div style='width:300px;height:10px'></div></div></div></div></body>"#, "0,0,100,10"),
    ("flex-minw-pct", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='display:grid;grid-template-columns:200px 100px'><div id=o style='display:flex;width:20px;min-width:50%;height:10px;justify-self:start'></div></div></div></body>"#, "0,0,100,10"),
    ("flex-maxw-pct-center", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='display:grid;grid-template-columns:200px 100px;justify-items:center'><div id=o style='display:flex;max-width:50%;height:10px'><div style='width:150px'></div></div></div></div></body>"#, "50,0,100,10"),
    ("flex-maxw-pct-fr", r#"<!doctype html><body style='margin:0'><div style='width:600px'><div style='display:grid;grid-template-columns:1fr 1fr;width:400px'><div id=o style='display:flex;max-width:50%;height:10px'></div></div></div></body>"#, "0,0,100,10"),
];

#[test]
fn a_grid_item_percent_min_and_max_width_bound_it() {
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
