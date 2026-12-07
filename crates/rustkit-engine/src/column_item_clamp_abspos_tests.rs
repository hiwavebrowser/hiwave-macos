//! WS-SIGNUP-FIELD-BOX: an absolutely positioned `height: 100%` overlay in a
//! column flex item whose height its own `min-height` or `max-height` set.
//!
//! workspace.google's signup form (a Material outlined text field): the
//! field is a `display: flex; min-height: 56px` item of an `inline-flex`
//! column, and its outline is an `absolute; height: 100%` span. Chrome for
//! Testing 148.0.7778.216 draws the outline 56 tall; the engine drew it 24,
//! the item's one-line content, so the typed text and caret hung under the
//! box's bottom edge. The item itself came out 56: the overlay was laid out
//! before the item reached that height and never again.
//!
//! Expected numbers: that Chrome, headless, `getBoundingClientRect` of
//! `#o` (x, y, width, height), for each item below in a `width: 360px`
//! column holding `<div id=c style="position: relative; {item}">
//! <span id=o style="position: absolute; top: 0; left: 0; width: 100%;
//! height: 100%; display: block"></span>` and a 24px block.

use super::*;

const CASES: &[(&str, &str, &str)] = &[
    // The form's shape: an inline-flex column, a flex item floored at 56.
    ("inline-flex", "display: flex; align-items: center; min-height: 56px", "0,0,360,56"),
    ("flex", "display: flex; align-items: center; min-height: 56px", "0,0,360,56"),
    ("flex", "min-height: 56px", "0,0,360,56"),
    ("flex", "max-height: 10px", "0,0,360,10"),
    // Unchanged: an item flexed or based to its height already matched.
    ("flex; height: 100px", "flex: 1", "0,0,360,100"),
    ("flex; height: 100px", "flex-basis: 70px", "0,0,360,70"),
];

#[test]
fn an_overlay_fills_a_column_item_its_min_or_max_height_sized() {
    let mut wrong = Vec::new();
    for (column, item, chrome) in CASES {
        let html = format!(
            "<!doctype html><body style='margin:0'><div style='display: {column}; flex-direction: column; width: 360px'>\
             <div id=c style='position: relative; {item}'><span id=o style='position: absolute; top: 0; left: 0; \
             width: 100%; height: 100%; display: block'></span><div style='height: 24px; width: 100px'></div></div></div></body>"
        );
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine
            .create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 })
            .expect("view");
        engine.load_html(view, &html).expect("load");
        let got = engine
            .execute_script(
                view,
                "(function () { var r = document.getElementById('o').getBoundingClientRect(); \
                 return String([r.x, r.y, r.width, r.height].map(Math.round).join(',')); })()",
            )
            .expect("script");
        let got = got.trim_start_matches("String(\"").trim_end_matches("\")").to_string();
        if got != *chrome {
            wrong.push(format!("{column} / {item}: chrome {chrome} here {got}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The field's outline is itself a flex container, and its three notch
/// spans (`height: 100%`) draw the border: they took the outline's height
/// before the item reached 56, so the box still drew 24 tall (Chrome 148:
/// the span is 12x56 at the field's corner).
#[test]
fn an_overlays_percent_height_children_follow_it_to_the_items_height() {
    let html = "<!doctype html><body style='margin:0'><div style='display:inline-flex;flex-direction:column;width:360px'>\
        <div id=c style='position:relative;display:flex;align-items:center;min-height:56px'>\
        <span id=o style='position:absolute;top:0;left:0;width:100%;height:100%;display:flex'>\
        <span id=n style='display:block;width:12px;height:100%'></span></span>\
        <div style='height:24px;width:100px'></div></div></div></body>";
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 })
        .expect("view");
    engine.load_html(view, html).expect("load");
    let got = engine
        .execute_script(
            view,
            "(function () { var r = document.getElementById('n').getBoundingClientRect(); \
             return String([r.x, r.y, r.width, r.height].map(Math.round).join(',')); })()",
        )
        .expect("script");
    assert_eq!(got.trim_start_matches("String(\"").trim_end_matches("\")"), "0,0,12,56");
}
