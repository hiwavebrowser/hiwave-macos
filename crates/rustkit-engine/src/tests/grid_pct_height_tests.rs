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
        };
    }
    format!("<html><body>{inner}</body></html>")
}

/// The second layout a cyclic percentage takes must not double per level of
/// nesting: twice the depth (up to 12) costs no more than about twice the boxes
/// laid out, whether the percentage children already have their height (the
/// pass is skipped), must grow at every level, or take the pass with the rest
/// of the chain beside them.
#[test]
fn nested_percent_grids_cost_no_more_than_twice_as_much_at_twice_the_depth() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
    let mut visits = |levels: usize, nest: Nest| {
        engine.load_html(id, &nested_percent_grids(1, nest)).expect("load_html");
        rustkit_layout::take_layout_visits();
        rustkit_layout::layout_memo::take_memo_counters();
        let reruns = rustkit_layout::grid::percent_reruns_for_test();
        engine.load_html(id, &nested_percent_grids(levels, nest)).expect("load_html");
        let hits = rustkit_layout::layout_memo::take_memo_counters().hits;
        (rustkit_layout::take_layout_visits(), rustkit_layout::grid::percent_reruns_for_test() - reruns, hits)
    };
    let mut over = Vec::new();
    // With the memo off too: a page whose inputs change between the passes
    // gets no restores, and must not double per level either.
    for memo in [rustkit_layout::layout_memo::MemoMode::On, rustkit_layout::layout_memo::MemoMode::Off] {
        rustkit_layout::layout_memo::set_memo_mode(Some(memo));
        for nest in [Nest::Fits, Nest::Grows, Nest::Beside] {
            for half in [3, 4, 5, 6] {
                let ((a, ra, ha), (b, rb, hb)) = (visits(half, nest), visits(half * 2, nest));
                println!(
                    "COUNTED memo {memo:?} {nest:?} {half} levels: {a} boxes, {ra} second passes, {ha} memo hits; {} levels: {b} boxes, {rb} second passes, {hb} memo hits",
                    half * 2
                );
                if b > a * 5 / 2 {
                    over.push(format!("memo {memo:?} {nest:?} {half} levels: {a} boxes laid out, {} levels: {b}", half * 2));
                }
            }
        }
    }
    rustkit_layout::layout_memo::set_memo_mode(None);
    assert!(over.is_empty(), "\n{}", over.join("\n"));
}

/// At every level of `nested_percent_grids(_, Nest::Grows)` the percentage child fills
/// its row: the innermost `height: 100%` grid is as tall as the item beside it.
#[test]
fn nested_percent_grids_fill_their_rows_at_every_level() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
    engine.load_html(id, &nested_percent_grids(4, Nest::Grows)).expect("load_html");
    let heights = engine
        .execute_script(id, "Array.prototype.map.call(document.querySelectorAll('[style*=\"height:100%\"]'), function (e) { return Math.round(e.getBoundingClientRect().height); }).join(' ')")
        .expect("script");
    // Sides 160, 130, 100, 70 from the outside in; each item has 2px padding.
    assert_eq!(heights, "String(\"156 126 96 66\")", "heights of the percentage children, outside in");
}
