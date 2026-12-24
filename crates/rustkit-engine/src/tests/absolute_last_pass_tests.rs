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

/// Wrong on develop too, with the same answer: a box in a static scroller adds to its extent, one
/// in a fixed box to the page's; `justify-items` and `align-items` do not place a grid's absolute
/// children, nor has one in a grid item its static position; a percentage `min-height` or
/// `max-height` of a containing block with an auto height; a hit on a fixed box under a later one.
const GAPS: &[&str] = &[
    "overflow-static-scroller-not-its-block",
    "overflow-of-the-page-from-a-fixed-box-adds-none",
    "static-flex-larger-than-the-box",
    "static-grid-start-center",
    "static-grid-start-end",
    "static-grid-center-start",
    "static-grid-center-center",
    "static-grid-center-end",
    "static-grid-end-start",
    "static-grid-end-center",
    "static-grid-end-end",
    "static-grid-stretch-center",
    "static-grid-stretch-end",
    "static-grid-place-self",
    "static-grid-one-inset",
    "static-in-a-grid-item",
    "static-in-a-static-grid-item",
    "static-in-a-centred-grid-item",
    "percent-in-a-stretched-grid-item",
    "percent-of-a-min-height",
    "order-not-clipped-by-a-static-scroller",
    "order-in-a-fixed-box",
];

fn text(engine: &mut Engine, view: EngineViewId, script: &str) -> String {
    let got = engine.execute_script(view, script).expect("script");
    got.trim_start_matches("String(\"").trim_end_matches("\")").to_string()
}

/// The cases in parts, by the start of their names. A test holds the GPU from its first engine to its
/// end: all 137 pages in one test held it 104 s alone on a hosted runner and 181 s on a loaded machine,
/// while every GPU test queued behind it waited.
const PARTS: &[(&str, &[&str])] = &[
    ("overflow", &["overflow-"]),
    ("static_flex_row", &["static-flex-row-"]),
    ("static_flex_column", &["static-flex-column-"]),
    ("static_flex_other", &["static-flex-", "static-in-a-flex-"]),
    ("static_grid", &["static-grid-", "static-in-", "insets-"]),
    ("nested_and_percent", &["nested-", "percent-"]),
    ("fixed_and_sticky", &["fixed-", "sticky-"]),
    ("order", &["order-"]),
    ("page", &["page-"]),
];

/// The part a case is in: the first part with a prefix of its name.
fn part_of(name: &str) -> Option<&'static str> {
    PARTS.iter().find(|(_, starts)| starts.iter().any(|s| name.starts_with(s))).map(|(part, _)| *part)
}

fn cases() -> serde_json::Value {
    serde_json::from_str(include_str!("../../../../tools/parity_oracle/absolute_last_pass_cases.json")).expect("case file")
}

/// Every case is in a part, every part has a case, and every name on GAPS is a case: splitting the test
/// drops nothing. No engine.
#[test]
fn every_case_is_in_a_part() {
    let data = cases();
    let names: Vec<&str> = data["cases"].as_array().expect("cases").iter().map(|c| c["name"].as_str().unwrap()).collect();
    let lost: Vec<&&str> = names.iter().filter(|n| part_of(n).is_none()).collect();
    assert!(lost.is_empty(), "cases in no part: {lost:?}");
    let empty: Vec<&str> = PARTS.iter().map(|(p, _)| *p).filter(|p| !names.iter().any(|n| part_of(n) == Some(p))).collect();
    assert!(empty.is_empty(), "parts with no case: {empty:?}");
    let unknown: Vec<&&str> = GAPS.iter().filter(|g| !names.contains(g)).collect();
    assert!(unknown.is_empty(), "GAPS that are no case: {unknown:?}");
}

/// Runs `check` on the cases of one part (`None`: all of them).
fn each_case(part: Option<&str>, gaps: &[&str], mut check: impl FnMut(&str, &str, &str, &str, (u32, u32)) -> Vec<String>) {
    let data = cases();
    let size = (data["viewport"][0].as_u64().unwrap() as u32, data["viewport"][1].as_u64().unwrap() as u32);
    let expr = data["expr"].as_str().unwrap();
    let cases: Vec<&serde_json::Value> = data["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .filter(|c| part.is_none() || part_of(c["name"].as_str().unwrap()) == part)
        .collect();
    let mut wrong = Vec::new();
    for case in &cases {
        let of = |key: &str| case[key].as_str().unwrap();
        let lines = check(of("name"), of("html"), expr, of("chrome_boxes"), size);
        match (lines.is_empty(), gaps.contains(&of("name"))) {
            (false, false) => wrong.push(format!("{}:\n  {}", of("name"), lines.join("\n  "))),
            (true, true) => wrong.push(format!("{} is right now: take it off GAPS", of("name"))),
            _ => {}
        }
    }
    assert!(wrong.is_empty(), "{} of {} wrong\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

/// Each part of `absolute_boxes_are_sized_placed_scrolled_and_hit_as_in_chrome` is a test of its own.
macro_rules! part_tests {
    ($($test:ident: $part:literal),* $(,)?) => {
        $(
            #[test]
            fn $test() {
                absolute_boxes_are_sized_placed_scrolled_and_hit_as_in_chrome($part);
            }
        )*
    };
}

part_tests! {
    absolute_boxes_are_sized_placed_scrolled_and_hit_as_in_chrome_overflow: "overflow",
    absolute_boxes_are_sized_placed_scrolled_and_hit_as_in_chrome_static_flex_row: "static_flex_row",
    absolute_boxes_are_sized_placed_scrolled_and_hit_as_in_chrome_static_flex_column: "static_flex_column",
    absolute_boxes_are_sized_placed_scrolled_and_hit_as_in_chrome_static_flex_other: "static_flex_other",
    absolute_boxes_are_sized_placed_scrolled_and_hit_as_in_chrome_static_grid: "static_grid",
    absolute_boxes_are_sized_placed_scrolled_and_hit_as_in_chrome_nested_and_percent: "nested_and_percent",
    absolute_boxes_are_sized_placed_scrolled_and_hit_as_in_chrome_fixed_and_sticky: "fixed_and_sticky",
    absolute_boxes_are_sized_placed_scrolled_and_hit_as_in_chrome_order: "order",
    absolute_boxes_are_sized_placed_scrolled_and_hit_as_in_chrome_page: "page",
}

fn absolute_boxes_are_sized_placed_scrolled_and_hit_as_in_chrome(part: &str) {
    each_case(Some(part), GAPS, |name, html, expr, chrome, (w, h)| {
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds::new(0, 0, w, h)).expect("view");
        let got = [MemoMode::On, MemoMode::Verify].map(|mode| {
            set_memo_mode(Some(mode));
            set_memo_min_subtree(Some(1));
            engine.load_html(view, html).expect("load_html");
            text(&mut engine, view, expr)
        });
        set_memo_mode(None);
        set_memo_min_subtree(None);
        assert_eq!(got[0], got[1], "{name}: with the layout memo and with it checked");
        let mut lines = Vec::new();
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
    each_case(None, &[], |_, html, _, chrome, (w, h)| {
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
