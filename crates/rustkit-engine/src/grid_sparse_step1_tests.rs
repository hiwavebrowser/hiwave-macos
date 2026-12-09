//! GRID-SPARSE-STEP1 (#1737 R1 nit): CSS Grid 1 §8.5 step 1 places the items locked to a row
//! (a definite row, an auto column) in order, and in sparse flow each goes after the items step 1
//! already put in that row, not into the first free column. They differ when a hole is left before
//! an earlier step-1 item: on a 4-column grid with `x` at column 2, `a` (row 1, span 2) takes
//! columns 3-4, and `b` (row 1) goes to the implicit column 5, not the hole at column 1. Dense flow
//! fills the hole. Chrome 148.0.7778.216: sparse `x@50 a@100 b@200`, dense `b@0`.

use super::*;

fn lefts(flow: &str) -> String {
    let html = format!(
        "<style>body{{margin:0}}#g{{display:grid;grid-template-columns:repeat(4,50px);grid-auto-columns:50px;grid-auto-flow:{flow}}}\
         #g>div{{height:20px}}</style><div id=g><div id=x style=\"grid-row:1;grid-column:2\">x</div>\
         <div id=a style=\"grid-row:1;grid-column:span 2\">a</div><div id=b style=\"grid-row:1\">b</div></div>"
    );
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
    engine.load_html(id, &html).expect("load_html");
    let value = engine
        .execute_script(
            id,
            "Array.prototype.map.call(document.querySelectorAll('#g>div'), function (d) { return d.id + '@' + d.offsetLeft + ',' + d.offsetTop; }).join(' ')",
        )
        .expect("script");
    value.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&value).to_string()
}

#[test]
fn a_row_locked_item_goes_after_the_earlier_ones_in_sparse_flow() {
    assert_eq!(lefts("row"), "x@50,0 a@100,0 b@200,0");
}

#[test]
fn dense_flow_fills_the_hole() {
    assert_eq!(lefts("row dense"), "x@50,0 a@100,0 b@0,0");
}
