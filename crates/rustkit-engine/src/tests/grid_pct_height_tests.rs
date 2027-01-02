//! A child at `height: 100%` inside a grid item whose row is sized by its
//! content. GitHub's header panels put a flex column (`Group__`) at
//! `height: 100%` in a padded grid cell; Chrome 148 sizes the row from the
//! content and then fills it, we sized the panels 306 / 178 / 250 / 274 px
//! high against Chrome's 415.5 / 331.8 / 313.6 / 401.3.
//!
//! `tools/parity_oracle/grid_pct_height_cases.json` holds the pages and the
//! pinned Chromium's box for every element with an id
//! (`grid_flexible_row_log.mjs --file grid_pct_height_cases.json --write`).
//! Run by the rustkit-engine suite (headless).

use super::*;

/// The expression `grid_flexible_row_log.mjs` evaluates (`BOXES_XYWH`).
const BOXES: &str = "Array.prototype.map.call(document.querySelectorAll('[id]'), function (e) {\
    var r = e.getBoundingClientRect();\
    return e.id + ':' + Math.round(r.left) + ':' + Math.round(r.top) + ':' + Math.round(r.width) + ':' + Math.round(r.height);\
    }).join(' ')";

/// Pages that differ for another reason: a flex container that stretches a grid does not stretch the grid's `auto`
/// rows (the grid is 400px high, its row stays at the 200px of its content).
const GAPS: [&str; 2] = ["a-nested-grid-in-a-flex-item-stretched", "a-nested-grid-in-a-row-that-wraps"];

#[test]
fn a_percent_height_child_of_a_grid_item_lets_the_row_grow_as_in_chrome() {
    use rustkit_layout::layout_memo::{set_memo_mode, MemoMode};
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/grid_pct_height_cases.json")).expect("case file");
    let (w, h) = (data["viewport"][0].as_u64().unwrap(), data["viewport"][1].as_u64().unwrap());
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, w as u32, h as u32)).expect("headless view");
    let mut wrong = Vec::new();
    for memo in [MemoMode::On, MemoMode::Off] {
        set_memo_mode(Some(memo));
        for case in data["cases"].as_array().expect("cases") {
            let name = case["name"].as_str().unwrap();
            let chrome = case["chrome_boxes"].as_str().expect("run grid_flexible_row_log.mjs --write");
            engine.load_html(id, case["html"].as_str().unwrap()).expect("load_html");
            let value = engine.execute_script(id, BOXES).expect("script");
            let got = value.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&value);
            if GAPS.contains(&name) {
                if got == chrome {
                    wrong.push(format!("{name}, memo {memo:?} is right now: take it off GAPS"));
                }
            } else if got != chrome {
                wrong.push(format!("{name}, memo {memo:?}\n   engine {got}\n   chrome {chrome}"));
            }
        }
    }
    set_memo_mode(None);
    assert!(wrong.is_empty(), "{} of the pages differ from Chrome:\n{}", wrong.len(), wrong.join("\n"));
}

/// How each level of [`nested_percent_grids`] is built.
#[derive(Clone, Copy, Debug)]
enum Nest {
    /// The next grid is in the `height: 100%` child, which sets its row.
    Fits,
    /// As `Fits`, but the item beside it is taller than everything nested in
    /// it, so at every level the percentage child must grow to its row.
    Grows,
    /// The next grid is in the item beside the percentage child, which makes
    /// the row taller, so every level takes the second pass with the rest of
    /// the chain beside it.
    Beside,
    /// As `Grows`, but the percentage child is a block and the next grid in
    /// it has an `auto` height: its rows are not set by the parent, so each
    /// level's second pass lays out the next grid's two passes again (the
    /// nesting the cap is for). With a `display: grid` child (`Grows`) the
    /// next grid is laid out at a definite height and its rows are final in
    /// its first pass.
    Deep,
}

/// Grids nested `levels` deep, each with a `height: 100%` child in a padded item.
fn nested_percent_grids(levels: usize, nest: Nest) -> String {
    let grid = "<div style='display:grid;grid-template-columns:1fr 1fr'>";
    let mut inner = String::from("<p>leaf</p>");
    for level in 0..levels {
        inner = match nest {
            Nest::Fits => format!("{grid}<div style='padding:2px'><div style='height:100%;display:grid'>{inner}</div></div><div><p>side</p></div></div>"),
            Nest::Grows => format!(
                "{grid}<div style='padding:2px'><div style='height:100%;display:grid'>{inner}</div></div><div style='height:{}px'></div></div>",
                40 + 30 * (level + 1)
            ),
            Nest::Beside => format!("{grid}<div style='padding:2px'><div style='height:100%'><p>pct</p></div></div><div>{inner}</div></div>"),
            Nest::Deep => format!(
                "{grid}<div style='padding:2px'><div style='height:100%'>{inner}</div></div><div style='height:{}px'></div></div>",
                40 + 30 * (level + 1)
            ),
        };
    }
    format!("<html><body>{inner}</body></html>")
}

/// The boxes `id:top:height` of every element with an id (whole pixels).
const TOPS: &str = "Array.prototype.map.call(document.querySelectorAll('[id]'), function (e) {\
    var r = e.getBoundingClientRect();\
    return e.id + ':' + Math.round(r.top) + ':' + Math.round(r.height);\
    }).join(' ')";

/// The second pass lays the items out in the rows the first pass found, as in
/// Chrome 148 (pinned, these pages, 2026-12-24); R1's points on #2332:
/// 1. a percentage child filled to its row does not grow the row again: a
///    50px header and a `height: 100%` child holding 300px keep a 350 row and
///    the child overflows (also with padding, a margin, and a second pass
///    inside another grid's);
/// 2. an item's estimate does not size the row in the second pass (seven
///    text nodes on one line are estimated at seven lines; the row is 40);
/// 3. a `display: grid; height: 100%` child is measured at its column's
///    width, as an auto height (four words a line each: 80);
/// 4. a grid with a definite height takes no second pass, so nested ones do
///    not reach the cap (six levels all 500).
/// Run by the rustkit-engine suite (headless).
#[test]
fn the_second_pass_keeps_the_rows_of_the_first_as_in_chrome() {
    // (name, R1 point, page, Chrome 148's boxes)
    let cases: &[(&str, &str, &str, &str)] = &[
        ("header", "1", "<!doctype html><style>body{margin:0;font:16px/20px Arial}.g{display:grid;width:400px}</style><div id=g class=g><div id=c><div id=h style=\"height:50px\"></div><div id=k style=\"height:100%\"><div id=b style=\"height:300px\"></div></div></div></div>", "g:0:350 c:0:350 h:0:50 k:50:350 b:50:300"),
        ("padding", "1", "<!doctype html><style>body{margin:0;font:16px/20px Arial}.g{display:grid;width:400px}</style><div id=g class=g><div id=c><div id=k style=\"height:100%;padding:10px\"><div id=b style=\"height:300px\"></div></div></div></div>", "g:0:320 c:0:320 k:0:340 b:10:300"),
        ("margin", "1", "<!doctype html><style>body{margin:0;font:16px/20px Arial}.g{display:grid;width:400px}</style><div id=g class=g><div id=c style=\"padding:1px\"><div id=k style=\"height:100%;margin:10px 0\"><div id=b style=\"height:300px\"></div></div></div></div>", "g:0:322 c:0:322 k:11:320 b:11:300"),
        ("nestedtall", "1", "<!doctype html><style>body{margin:0;font:16px/20px Arial}.g{display:grid;width:400px}</style><div id=g class=g style=\"grid-template-columns:1fr 1fr\"><div id=c><div id=k style=\"height:100%\"><div id=g2 style=\"display:grid\"><div id=c2><div id=h style=\"height:50px\"></div><div id=k2 style=\"height:100%\"><div id=b style=\"height:300px\"></div></div></div></div></div></div><div id=s style=\"height:400px\"></div></div>", "g:0:400 c:0:400 k:0:400 g2:0:350 c2:0:350 h:0:50 k2:50:350 b:50:300 s:0:400"),
        ("nestedshort", "1", "<!doctype html><style>body{margin:0;font:16px/20px Arial}.g{display:grid;width:400px}</style><div id=g class=g style=\"grid-template-columns:1fr 1fr\"><div id=c><div id=k style=\"height:100%\"><div id=g2 style=\"display:grid\"><div id=c2><div id=h style=\"height:50px\"></div><div id=k2 style=\"height:100%\"><div id=b style=\"height:300px\"></div></div></div></div></div></div><div id=s style=\"height:100px\"></div></div>", "g:0:350 c:0:350 k:0:350 g2:0:350 c2:0:350 h:0:50 k2:50:350 b:50:300 s:0:100"),
        ("borderbox", "2", "<!doctype html><style>body{margin:0;font:16px/20px Arial}.g{display:grid;width:400px}</style><div id=g class=g><div id=c><div id=k style=\"height:100%;box-sizing:border-box;padding:10px\"><b>a</b> b <b>c</b> d <b>e</b> f <b>g</b></div></div></div>", "g:0:40 c:0:40 k:0:40"),
        ("narrowgrid", "3", "<!doctype html><style>body{margin:0;font:16px/20px Arial}.g{display:grid;width:400px}</style><div id=g class=g style=\"width:200px;grid-template-columns:1fr 1fr\"><div id=c><div id=k style=\"display:grid;height:100%\"><p id=t style=\"margin:0\">mmmmmm mmmmmm mmmmmm mmmmmm</p></div></div><div id=s style=\"height:20px\"></div></div>", "g:0:80 c:0:80 k:0:80 t:0:80 s:0:20"),
        ("definite6", "4", "<!doctype html><style>body{margin:0;font:16px/20px Arial}.g{display:grid;width:400px}</style><div id=g style=\"display:grid;height:500px\"><div><div class=q id=q1 style=\"display:grid;height:100%\"><div><div class=q id=q2 style=\"display:grid;height:100%\"><div><div class=q id=q3 style=\"display:grid;height:100%\"><div><div class=q id=q4 style=\"display:grid;height:100%\"><div><div class=q id=q5 style=\"display:grid;height:100%\"><div><div class=q id=q6 style=\"display:grid;height:100%\"><p style=\"margin:0\">x</p></div></div></div></div></div></div></div></div></div></div></div></div></div>", "g:0:500 q1:0:500 q2:0:500 q3:0:500 q4:0:500 q5:0:500 q6:0:500"),
    ];
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
    let mut wrong = Vec::new();
    for (name, point, html, chrome) in cases {
        engine.load_html(id, html).expect("load_html");
        let value = engine.execute_script(id, TOPS).expect("script");
        let got = value.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&value);
        if got != *chrome {
            wrong.push(format!("{name} (point {point})\n   engine {got}\n   chrome {chrome}"));
        }
    }
    assert!(wrong.is_empty(), "{} of the pages differ from Chrome:\n{}", wrong.len(), wrong.join("\n"));
}

/// What the cyclic percentage costs, against the same page without it
/// (`set_percent_second_pass_for_test(false)`: develop's layout), at 3, 6, 10
/// and 12 levels, with the layout memo on and off (a page whose inputs change
/// between the passes gets no restores). The page without it is not linear in
/// two shapes (develop lays each level's subtree out more than once: `Grows`
/// grows faster than the depth, `Deep` about doubles a level), so the bound is
/// on the ratio:
/// - percentage children that already have their height (`Fits`) and the chain
///   beside the percentage child (`Beside`): no extra work (within 5%);
/// - children that must grow at every level (`Grows`, whose `display: grid`
///   percentage children are measured as `auto` grids, so their second passes
///   nest too) and second passes nested in one another (`Deep`): at most 5
///   times, and the ratio stops growing once the nesting reaches the cap of 4
///   (from 10 to 12 levels it grows by no more than 15%). Each nested second
///   pass lays its subtree out once more, so without the cap the ratio would
///   grow with the depth.
#[test]
fn nested_percent_grids_cost_a_bounded_share_of_the_page_without_the_second_pass() {
    use rustkit_layout::grid::{percent_passes_capped_for_test, percent_reruns_for_test, set_percent_second_pass_for_test};
    use rustkit_layout::layout_memo::{set_memo_mode, take_memo_counters, MemoMode};
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
    let mut visits = |levels: usize, nest: Nest, on: bool| {
        set_percent_second_pass_for_test(on);
        engine.load_html(id, &nested_percent_grids(1, nest)).expect("load_html");
        rustkit_layout::take_layout_visits();
        take_memo_counters();
        let (reruns, capped) = (percent_reruns_for_test(), percent_passes_capped_for_test());
        engine.load_html(id, &nested_percent_grids(levels, nest)).expect("load_html");
        let hits = take_memo_counters().hits;
        let boxes = rustkit_layout::take_layout_visits() as i64;
        let (reruns, capped) = (percent_reruns_for_test() - reruns, percent_passes_capped_for_test() - capped);
        set_percent_second_pass_for_test(true);
        (boxes, reruns, capped, hits)
    };
    let mut over = Vec::new();
    for memo in [MemoMode::On, MemoMode::Off] {
        set_memo_mode(Some(memo));
        for nest in [Nest::Fits, Nest::Grows, Nest::Beside, Nest::Deep] {
            let bound = match nest {
                Nest::Fits | Nest::Beside => 1.05,
                Nest::Grows | Nest::Deep => 5.0,
            };
            let mut ratios = Vec::new();
            for levels in [3, 6, 10, 12] {
                let (off, _, _, _) = visits(levels, nest, false);
                let (on, reruns, capped, hits) = visits(levels, nest, true);
                let ratio = on as f64 / off.max(1) as f64;
                println!(
                    "COUNTED memo {memo:?} {nest:?} {levels} levels: {on} boxes ({off} without the second pass, {ratio:.2}x), {reruns} second passes, {capped} capped, {hits} memo hits"
                );
                if ratio > bound {
                    over.push(format!("memo {memo:?} {nest:?} {levels} levels: {on} boxes, {off} without the second pass ({ratio:.2}x, bound {bound}x)"));
                }
                ratios.push((levels, ratio));
            }
            let at = |l: usize| ratios.iter().find(|r| r.0 == l).map_or(0.0, |r| r.1);
            if matches!(nest, Nest::Grows | Nest::Deep) && at(12) > at(10) * 1.15 {
                over.push(format!("memo {memo:?} {nest:?}: {:.2}x at 10 levels, {:.2}x at 12: the cap does not hold the ratio", at(10), at(12)));
            }
        }
    }
    set_memo_mode(None);
    assert!(over.is_empty(), "\n{}", over.join("\n"));
}

/// At every level of 4 levels of `Nest::Deep` (four nested second passes,
/// within the cap) the percentage child fills its row, as in Chrome 148 on the
/// same page: 156 126 96 66. (`Nest::Grows` is not pinned here: Chrome stretches
/// each `display: grid` percentage child's next grid to its height, 156 152 148
/// 144, and a stretched auto-height grid item does not stretch its own rows in
/// RustKit; that is not this change.)
#[test]
fn nested_percent_grids_fill_their_rows_at_every_level() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
    engine.load_html(id, &nested_percent_grids(4, Nest::Deep)).expect("load_html");
    let heights = engine
        .execute_script(id, "Array.prototype.map.call(document.querySelectorAll('[style*=\"height:100%\"]'), function (e) { return Math.round(e.getBoundingClientRect().height); }).join(' ')")
        .expect("script");
    // Sides 160, 130, 100, 70 from the outside in; each item has 2px padding.
    assert_eq!(heights, "String(\"156 126 96 66\")", "heights of the percentage children, outside in");
}

/// Below the nesting cap (four second passes inside one another) a percentage
/// child keeps its measured height: at 6 levels of `Nest::Deep` the outer 4
/// fill their rows (sides 220, 190, 160, 130 less 4px of padding) and the inner
/// 2 do not (the fifth is the 70px grid inside it; the sixth is its line of
/// text). Chrome 148 fills all six (216 186 156 126 96 66). A change to the
/// cap changes this test.
#[test]
fn percentage_children_below_four_nested_second_passes_keep_their_auto_height() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
    engine.load_html(id, &nested_percent_grids(6, Nest::Deep)).expect("load_html");
    let value = engine
        .execute_script(id, "Array.prototype.map.call(document.querySelectorAll('[style*=\"height:100%\"]'), function (e) { return Math.round(e.getBoundingClientRect().height); }).join(' ')")
        .expect("script");
    let heights: Vec<i64> = value
        .trim_start_matches("String(\"")
        .trim_end_matches("\")")
        .split(' ')
        .map(|h| h.parse().expect("a height"))
        .collect();
    assert_eq!(heights[..5], [216, 186, 156, 126, 70], "heights of the percentage children, outside in: {heights:?}");
    assert!(heights[5] < 66, "the sixth keeps its text's height, not its row's 66: {heights:?}");
}
