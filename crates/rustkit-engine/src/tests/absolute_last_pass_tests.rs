//! Every absolute box is laid out in one last pass by the root, once the flow is final. What
//! could go wrong with that, beside Chrome 148: what a box adds to a scroller's extent and its
//! scrollbars, its static position in flex and grid boxes, boxes in boxes, percentage heights,
//! boxes in fixed and sticky ones, what a point hits and what is painted there.
//!
//! `tools/parity_oracle/absolute_last_pass_cases.json` (`grid_flexible_row_log.mjs --file
//! absolute_last_pass_cases.json --write`). No font is measured in the pages.
#![cfg(feature = "headless")]

use super::*;
use rustkit_layout::layout_memo::{set_memo_min_subtree, set_memo_mode, MemoMode};

fn text(engine: &mut Engine, view: EngineViewId, script: &str) -> String {
    let got = engine.execute_script(view, script).expect("script");
    got.trim_start_matches("String(\"").trim_end_matches("\")").to_string()
}

fn each_case(mut check: impl FnMut(&str, &str, &str, &str, (u32, u32)) -> Vec<String>) {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/absolute_last_pass_cases.json")).expect("case file");
    let size = (data["viewport"][0].as_u64().unwrap() as u32, data["viewport"][1].as_u64().unwrap() as u32);
    let (cases, expr) = (data["cases"].as_array().expect("cases"), data["expr"].as_str().unwrap());
    let mut wrong = Vec::new();
    for case in cases {
        let of = |key: &str| case[key].as_str().unwrap();
        let lines = check(of("name"), of("html"), expr, of("chrome_boxes"), size);
        if !lines.is_empty() {
            wrong.push(format!("{}:\n  {}", of("name"), lines.join("\n  ")));
        }
    }
    assert!(wrong.is_empty(), "{} of {} wrong\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

#[test]
fn absolute_boxes_are_sized_placed_scrolled_and_hit_as_in_chrome() {
    each_case(|_, html, expr, chrome, (w, h)| {
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds::new(0, 0, w, h)).expect("view");
        let mut got = [MemoMode::On, MemoMode::Verify].map(|mode| {
            set_memo_mode(Some(mode));
            set_memo_min_subtree(Some(1));
            engine.load_html(view, html).expect("load_html");
            text(&mut engine, view, expr)
        });
        set_memo_mode(None);
        set_memo_min_subtree(None);
        let mut lines = Vec::new();
        if got[0] != got[1] {
            lines.push(format!("without the memo {}", std::mem::take(&mut got[1])));
        }
        if got[0] != chrome {
            let differ = |a: &str, b: &str| {
                let b: Vec<&str> = b.split(" | ").collect();
                a.split(" | ").filter(|part| !b.contains(part)).collect::<Vec<_>>().join(" | ")
            };
            lines.push(format!("rustkit {}", differ(&got[0], chrome)));
            lines.push(format!("chrome  {}", differ(chrome, &got[0])));
        }
        lines
    });
}

/// Each box has its own colour: a point shows the colour of the box Chrome hits there.
#[test]
fn the_box_chrome_hits_is_the_one_painted() {
    each_case(|_, html, _, chrome, (w, h)| {
        let points: Vec<&str> = chrome.split(" | ").filter_map(|part| part.strip_prefix("at ")).collect();
        if points.is_empty() {
            return Vec::new();
        }
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds::new(0, 0, w, h)).expect("view");
        engine.load_html(view, html).expect("load_html");
        let mut lines = Vec::new();
        for point in points {
            let (at, id) = point.split_once(' ').unwrap();
            let (x, y) = at.split_once(',').unwrap();
            let want = text(
                &mut engine,
                view,
                &format!("(function () {{ var e = document.getElementById('{id}'); return e ? getComputedStyle(e).backgroundColor : 'rgb(255, 255, 255)'; }})()"),
            );
            let (width, _, rgba) = engine.frame_rgba(view).expect("frame");
            let i = ((y.parse::<u32>().unwrap() * width + x.parse::<u32>().unwrap()) * 4) as usize;
            let got = format!("rgb({}, {}, {})", rgba[i], rgba[i + 1], rgba[i + 2]);
            if got != want {
                lines.push(format!("at {at}: painted {got}, Chrome {id} {want}"));
            }
        }
        lines
    });
}
