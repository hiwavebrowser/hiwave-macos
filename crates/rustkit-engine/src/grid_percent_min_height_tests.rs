//! GRID-PERCENT-MIN-HEIGHT-ROW: an auto-height grid's auto rows stretch to
//! a percentage `min-height` (css-grid-1 §11.8, `align-content: normal`
//! behaves as `stretch`), as they already did to a pixel one. The grid pass
//! read only pixel and font/viewport-relative `min-height`, so `min-height:
//! 50%` under a 200px parent left its row at the content (Chrome 148: the
//! item is 100 tall; the engine 18 or its content).
//!
//! Expected numbers: Chrome for Testing 148.0.7778.216, headless, an
//! 800x600 view, `getBoundingClientRect` of `#o` (x, y, width, height),
//! rounded.

use super::*;

const CASES: &[(&str, &str, &str)] = &[
    ("one-auto-row", r#"<!doctype html><body style='margin:0'><div style='height:200px'><div style='display:grid;min-height:50%;'><div id=o><div style='height:10px'></div></div></div></div></body>"#, "0,0,800,100"),
    ("two-rows-gap", r#"<!doctype html><body style='margin:0'><div style='height:200px'><div style='display:grid;min-height:50%;row-gap:10px'><div id=o><div style='height:10px'></div></div><div style='height:10px'></div></div></div></body>"#, "0,0,800,45"),
    ("fixed-and-auto", r#"<!doctype html><body style='margin:0'><div style='height:200px'><div style='display:grid;min-height:50%;grid-template-rows:20px auto'><div style='height:5px'></div><div id=o><div style='height:10px'></div></div></div></div></body>"#, "0,20,800,80"),
    ("align-center", r#"<!doctype html><body style='margin:0'><div style='height:200px'><div style='display:grid;min-height:50%;align-content:center'><div id=o><div style='height:10px'></div></div></div></div></body>"#, "0,45,800,10"),
    ("border-box-pad", r#"<!doctype html><body style='margin:0'><div style='height:200px'><div style='display:grid;min-height:50%;box-sizing:border-box;padding:10px'><div id=o><div style='height:10px'></div></div></div></div></body>"#, "10,10,780,80"),
    ("auto-parent", r#"<!doctype html><body style='margin:0'><div><div style='display:grid;min-height:50%'><div id=o><div style='height:10px'></div></div></div></div></body>"#, "0,0,800,10"),
];

#[test]
fn a_grids_auto_rows_stretch_to_a_percent_min_height() {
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
