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

#[test]
fn a_percent_height_child_of_a_grid_item_lets_the_row_grow_as_in_chrome() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/grid_pct_height_cases.json")).expect("case file");
    let (w, h) = (data["viewport"][0].as_u64().unwrap(), data["viewport"][1].as_u64().unwrap());
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, w as u32, h as u32)).expect("headless view");
    let mut wrong = Vec::new();
    for case in data["cases"].as_array().expect("cases") {
        let name = case["name"].as_str().unwrap();
        let chrome = case["chrome_boxes"].as_str().expect("run grid_flexible_row_log.mjs --write");
        engine.load_html(id, case["html"].as_str().unwrap()).expect("load_html");
        let value = engine.execute_script(id, BOXES).expect("script");
        let got = value.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&value);
        if got != chrome {
            wrong.push(format!("{name}\n   engine {got}\n   chrome {chrome}"));
        }
    }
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

/// What the cyclic percentage costs, against the same page without it
/// (`set_percent_second_pass_for_test(false)`: develop's layout), at 3, 6, 10
/// and 12 levels, with the layout memo on and off (a page whose inputs change
/// between the passes gets no restores): the boxes laid out stay within 3 times
/// the page without it at every depth, and what it adds grows about linearly
/// (from 6 to 12 levels by no more than 2.5 times what it added from 3 to 6;
/// twice is linear, four times grows with the square). The shapes: percentage
/// children that already have their height (the pass is skipped), ones that
/// must grow at every level, the chain beside the percentage child, and
/// nested second passes (`Nest::Deep`, capped at 4).
#[test]
fn nested_percent_grids_cost_grows_linearly_with_the_depth() {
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
            let mut added = Vec::new();
            for levels in [3, 6, 10, 12] {
                let (off, _, _, _) = visits(levels, nest, false);
                let (on, reruns, capped, hits) = visits(levels, nest, true);
                println!(
                    "COUNTED memo {memo:?} {nest:?} {levels} levels: {on} boxes ({off} without the second pass), {reruns} second passes, {capped} capped, {hits} memo hits"
                );
                if on > off * 3 {
                    over.push(format!("memo {memo:?} {nest:?} {levels} levels: {on} boxes, {off} without the second pass"));
                }
                added.push((levels, on - off));
            }
            let at = |l: usize| added.iter().find(|a| a.0 == l).map_or(0, |a| a.1);
            if (at(12) - at(6)) * 2 > (at(6) - at(3)).max(4) * 5 {
                over.push(format!("memo {memo:?} {nest:?}: the second pass adds {} boxes at 3 levels, {} at 6, {} at 12", at(3), at(6), at(12)));
            }
        }
    }
    set_memo_mode(None);
    assert!(over.is_empty(), "\n{}", over.join("\n"));
}

/// At every level of 4 levels of `Nest::Grows` and of `Nest::Deep` (four
/// nested second passes, within the cap) the percentage child fills its row.
#[test]
fn nested_percent_grids_fill_their_rows_at_every_level() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
    for nest in [Nest::Grows, Nest::Deep] {
        // PROBE (to remove): which layouts give the final heights.
        if matches!(nest, Nest::Deep) {
            std::env::set_var("RUSTKIT_GRID_PCT_TRACE", "1");
            engine.load_html(id, &nested_percent_grids(2, nest)).expect("load_html");
            std::env::remove_var("RUSTKIT_GRID_PCT_TRACE");
            println!("PROBE traced Deep 2");
        }
        for memo in [rustkit_layout::layout_memo::MemoMode::Off, rustkit_layout::layout_memo::MemoMode::On] {
            rustkit_layout::layout_memo::set_memo_mode(Some(memo));
            let before = (rustkit_layout::grid::percent_reruns_for_test(), rustkit_layout::grid::percent_pass_depth_seen());
            engine.load_html(id, &nested_percent_grids(4, nest)).expect("load_html");
            let h = engine
                .execute_script(id, "Array.prototype.map.call(document.querySelectorAll('[style*=\"height:100%\"]'), function (e) { return Math.round(e.getBoundingClientRect().height) + '/' + e.offsetHeight; }).join(' ')")
                .expect("script");
            println!("PROBE {nest:?} memo {memo:?}: {h}; reruns {} -> {}, depth seen {:?} -> {:?}", before.0, rustkit_layout::grid::percent_reruns_for_test(), before.1, rustkit_layout::grid::percent_pass_depth_seen());
        }
        rustkit_layout::layout_memo::set_memo_mode(None);
        engine.load_html(id, &nested_percent_grids(4, nest)).expect("load_html");
        let heights = engine
            .execute_script(id, "Array.prototype.map.call(document.querySelectorAll('[style*=\"height:100%\"]'), function (e) { return Math.round(e.getBoundingClientRect().height); }).join(' ')")
            .expect("script");
        // Sides 160, 130, 100, 70 from the outside in; each item has 2px padding.
        assert_eq!(heights, "String(\"156 126 96 66\")", "{nest:?}: heights of the percentage children, outside in");
    }
}

/// Below the nesting cap (four second passes inside one another) a percentage
/// child keeps its measured height: at 6 levels of `Nest::Deep` the outer 4
/// fill their rows (sides 220, 190, 160, 130 less 4px of padding) and the inner
/// 2 do not (the fifth is the 70px grid inside it; the sixth is its line of
/// text). A change to the cap changes this test.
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
