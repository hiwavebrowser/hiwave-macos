//! ABS-CB-WIDTH: an out-of-flow box is sized and laid out in its containing block (CSS 2.1
//! §10.1, §10.3.7, §10.6.4), not in the static parent it sits in: percentages, the room to
//! shrink into, auto margins on both axes, the initial containing block and the viewport.
//!
//! `tools/parity_oracle/abspos_containing_width_cases.json` holds the pages and what Chrome for
//! Testing 148.0.7778.216 reports for every element with an id (`id:x:y:width:height`;
//! `grid_flexible_row_log.mjs --file abspos_containing_width_cases.json --write`).

use super::*;
use crate::incremental_layout::{set_mode_for_test, Mode};

const BOXES: &str = "Array.prototype.map.call(document.querySelectorAll('[id]'), function (e) {\
    var r = e.getBoundingClientRect();\
    return e.id + ':' + Math.round(r.left) + ':' + Math.round(r.top) + ':' + Math.round(r.width) + ':' + Math.round(r.height);\
    }).join(' ')";

fn boxes(engine: &mut Engine, view: EngineViewId) -> String {
    let got = engine.execute_script(view, BOXES).expect("script");
    got.trim_start_matches("String(\"").trim_end_matches("\")").to_string()
}

fn load(html: &str, w: u32, h: u32) -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds::new(0, 0, w, h)).expect("headless view");
    engine.load_html(view, html).expect("load_html");
    (engine, view)
}

#[test]
fn out_of_flow_boxes_take_their_containing_block_as_in_chrome() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/abspos_containing_width_cases.json")).expect("case file");
    let (w, h) = (data["viewport"][0].as_u64().unwrap(), data["viewport"][1].as_u64().unwrap());
    let cases = data["cases"].as_array().expect("cases");
    let mut wrong = Vec::new();
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let chrome = case["chrome_boxes"].as_str().expect("run grid_flexible_row_log.mjs --write");
        let (mut engine, view) = load(case["html"].as_str().unwrap(), w as u32, h as u32);
        let got = boxes(&mut engine, view);
        if got != chrome {
            wrong.push(format!("{name}:\n  rustkit {got}\n  chrome  {chrome}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} wrong\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

/// A width change on the containing block reaches a menu under a static box whose own inputs did
/// not change, and its columns. The page is compared with the same page loaded that way.
#[test]
fn a_menu_under_a_static_box_follows_its_containing_block() {
    let page = |width: u32| {
        format!(
            "<style>body{{margin:0}}#a{{position:absolute;left:0;width:100%}}#g{{display:grid;grid-template-columns:1fr 1fr}}</style>\
             <div id=c style='position:relative;width:{width}px;height:90px'><div style='width:40px'><div id=a><div id=g>\
             <p id=x>one two three four</p><p id=y>five</p></div></div></div></div>"
        )
    };
    let (mut engine, view) = load(&page(300), 800, 600);
    let before = boxes(&mut engine, view);
    engine.execute_script(view, "document.getElementById('c').style.width = '120px'").expect("script");
    let after = boxes(&mut engine, view);
    let (mut fresh, view) = load(&page(120), 800, 600);
    assert_ne!(before, after);
    assert_eq!(after, boxes(&mut fresh, view));
}

/// Incremental layout may not lay a static block out alone when an absolute box inside it
/// belongs to a containing block outside it (verify mode panics on any rect that differs).
#[test]
fn an_absolute_box_held_outside_the_changed_block_is_laid_out_right() {
    set_mode_for_test(Some(Mode::Verify));
    let html = "<style>body{margin:0}</style><div style='padding:3px'><div id=c style='position:relative;padding:5px;width:300px'><div><p id=t>b</p>\
                <div id=a style='position:absolute;left:0;bottom:0;width:100%;height:4px'></div></div></div><p>after</p></div>";
    let (mut engine, view) = load(html, 800, 600);
    engine
        .execute_script(view, "document.getElementById('t').firstChild.data = 'many more words in this text now '.repeat(8)")
        .expect("script");
    let got = boxes(&mut engine, view);
    set_mode_for_test(None);
    assert!(got.contains("a:3:"), "{got}");
    assert!(got.contains(":310:4"), "{got}");
}

/// The same for one beside the changed block: the block under it moves, the box does not, or
/// follows the bottom edge of a containing block that grows.
#[test]
fn an_absolute_box_beside_the_changed_block_stays_with_its_containing_block() {
    set_mode_for_test(Some(Mode::Verify));
    const BOX: &str = "position:absolute;right:0;width:9px;height:9px";
    let pages = [
        format!("<p id=t>b</p><div><div id=a style='{BOX};top:0'></div></div>"),
        format!("<div style='position:relative'><p id=t>b</p><div><div id=a style='{BOX};top:0'></div></div></div>"),
        format!("<div style='position:relative'><div><div id=a style='{BOX};bottom:0'></div></div><p id=t>b</p></div>"),
        format!("<p id=t>b</p><div>x<div id=a style='{BOX}'></div></div>"),
    ];
    for page in pages {
        let html = format!("<style>body,p{{margin:0}}</style>{page}<p>after</p>");
        let (mut engine, view) = load(&html, 800, 600);
        engine
            .execute_script(view, "document.getElementById('t').firstChild.data = 'many more words in this text now '.repeat(20)")
            .expect("script");
        let got = boxes(&mut engine, view);
        let after = html.replace(">b<", &format!(">{}<", "many more words in this text now ".repeat(20)));
        let (mut fresh, view) = load(&after, 800, 600);
        assert_eq!(got, boxes(&mut fresh, view), "{html}");
    }
    set_mode_for_test(None);
}
