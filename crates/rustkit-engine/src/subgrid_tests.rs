//! `grid-template-rows: subgrid` / `grid-template-columns: subgrid` (CSS
//! Grid 2 §9). RustKit has no subgrid: the keyword drops the declaration,
//! so a subgrid lays its items out on its own implicit tracks and cards
//! whose rows should line up across a row of cards (ebay's deals carousel,
//! `li.dp-subgrid-item`) do not. Expected boxes are Chrome for Testing
//! 148.0.7778.216's on this page (headless, 800 x 600), as
//! `x,y,width,height` of each probe's border box.

use super::*;
use crate::script_net_tests::serve_routes;

const PAGE: &str = r#"<!DOCTYPE html><html><head><style>
body { margin: 0 }
div { box-sizing: border-box }
#g1 { display: grid; grid-template-rows: repeat(3, auto); grid-auto-flow: column; grid-auto-columns: 200px; column-gap: 10px }
.card { grid-row: span 3; display: grid; grid-template-rows: subgrid }
#g4 { display: grid; grid-template-rows: repeat(4, auto); grid-auto-flow: column; grid-auto-columns: 150px; column-gap: 12px; row-gap: 0; margin-top: 10px }
.ec { grid-row: span 4; display: grid; grid-template-rows: subgrid; row-gap: 6px; padding: 8px 0 4px; border-bottom: 2px solid }
#g2 { display: grid; grid-template-columns: 100px auto 50px; column-gap: 10px; width: 500px; margin-top: 10px }
#sc { grid-column: 1 / 4; display: grid; grid-template-columns: subgrid }
#g3 { display: grid; grid-template-columns: 50px 60px 70px 80px; column-gap: 5px; margin-top: 10px }
#n1 { grid-column: 1 / 5; display: grid; grid-template-columns: subgrid; padding-left: 7px }
#n2 { grid-column: 2 / 4; display: grid; grid-template-columns: subgrid }
#g5 { display: grid; grid-template-columns: [a] 50px [b] 60px [c] 70px [d]; margin-top: 10px }
#s5 { grid-column: 1 / 4; display: grid; grid-template-columns: subgrid }
#g6 { display: grid; grid-template-columns: 120px 120px; grid-template-rows: auto auto; margin-top: 10px }
#s6 { grid-row: 1 / 3; grid-column: 1; display: grid; grid-template-rows: subgrid; grid-template-columns: subgrid }
#g7 { display: grid; grid-template-rows: repeat(3, minmax(0, auto)); grid-auto-flow: column; grid-auto-columns: 200px; column-gap: 10px; margin-top: 10px; font: 16px/20px sans-serif }
.c7 { grid-row: span 3; display: grid; grid-template-rows: subgrid }
.pg { display: grid; grid-template-columns: 50px 50px; grid-auto-rows: 10px; margin-top: 10px }
.pg > div { height: 5px }
</style></head><body>
<div id="g1">
 <div class="card" id="cA"><div id="k1" style="height:30px"></div><div id="k2" style="height:10px"></div><div id="k3" style="height:5px"></div></div>
 <div class="card" id="cB"><div id="k4" style="height:90px"></div><div id="k5" style="height:20px"></div><div id="k6" style="height:5px"></div></div>
</div>
<div id="g4">
 <div class="ec" id="k7"><div id="k8" style="height:150px"></div><div id="k9" style="height:20px"></div><div id="k10" style="height:40px"></div><div style="height:0"></div></div>
 <div class="ec"><div style="height:150px"></div><div id="k11" style="height:40px"></div><div id="k12" style="height:20px"></div><div style="height:0"></div></div>
</div>
<div id="g2">
 <div id="sc"><div id="k13" style="height:5px"></div><div id="k14" style="height:5px"><div style="width:140px;height:5px"></div></div><div id="k15" style="height:5px"></div></div>
 <div id="k16" style="grid-column:2;width:60px;height:5px"></div>
</div>
<div id="g3">
 <div id="n1"><div id="k17" style="height:5px"></div><div id="n2"><div id="k18" style="height:5px"></div><div id="k19" style="height:5px"></div></div><div id="k20" style="height:5px"></div></div>
</div>
<div id="g5">
 <div id="s5"><div id="k21" style="grid-column:b / d;height:5px"></div><div id="k22" style="grid-column:a;height:5px"></div></div>
</div>
<div id="g6">
 <div id="s6"><div id="k23" style="height:25px"></div><div id="k24" style="height:15px"></div></div>
 <div id="k25" style="grid-column:2;grid-row:1;height:40px"></div>
</div>
<div id="g7">
 <div class="c7"><div id="k26"><div style="display:inline-block;vertical-align:top;width:50px;height:100px"></div></div><div id="k27" style="display:flex"><span>a</span><span>b</span><span>c</span><span>d</span></div><div id="k28">x</div></div>
 <div class="c7"><div id="k29" style="height:20px"></div><div id="k30">one</div><div id="k31">two</div></div>
</div>
<div class="pg"><div id="k32" style="grid-row:3"></div><div id="k33" style="grid-column:1"></div><div id="k34"></div></div>
<div class="pg" style="grid-auto-flow:row dense"><div id="k35" style="grid-row:3"></div><div id="k36" style="grid-column:1"></div><div id="k37"></div></div>
<div class="pg"><div id="k38" style="grid-row:2"></div><div id="k39"></div><div id="k40" style="grid-column:2"></div></div>
<div class="pg"><div id="k41"></div><div id="k42" style="grid-row:1"></div><div id="k43" style="grid-column:1"></div></div>
</body></html>"#;

/// The border boxes of `#k{from}`..`#k{to}` as `k<n> x,y,w,h`.
fn boxes(from: usize, to: usize) -> Vec<String> {
    let server = serve_routes(vec![("/", "text/html", PAGE.to_string())]);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 })
        .expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    let expr = format!(
        "String((function () {{ var o = []; for (var k = {from}; k <= {to}; k++) {{ \
         var r = document.getElementById('k' + k).getBoundingClientRect(); \
         o.push('k' + k + ' ' + [r.x, r.y, r.width, r.height].map(function (v) {{ return Math.round(v * 100) / 100; }}).join(',')); }} \
         return o.join('|'); }})())"
    );
    let value = engine.execute_script(view, &expr).unwrap();
    let value = value
        .strip_prefix("String(\"")
        .and_then(|v| v.strip_suffix("\")"))
        .unwrap_or(&value)
        .to_string();
    value.split('|').map(str::to_string).collect()
}

/// ebay's card shape: two cards spanning three auto rows, each row as tall
/// as the taller card's item in it, so the second and third items line up.
#[test]
fn subgrid_rows_line_up_across_cards() {
    assert_eq!(
        boxes(1, 6),
        [
            "k1 0,0,200,30",
            "k2 0,90,200,10",
            "k3 0,110,200,5",
            "k4 210,0,200,90",
            "k5 210,90,200,20",
            "k6 210,110,200,5",
        ]
    );
}

/// The subgrid's own `row-gap` replaces the parent's between its tracks,
/// and its padding and border count in the edge tracks (CSS Grid 2 §9.5).
#[test]
fn subgrid_rows_take_their_own_gap_and_edge_padding() {
    assert_eq!(
        boxes(7, 12),
        [
            "k7 0,125,150,262",
            "k8 0,133,150,150",
            "k9 0,289,150,20",
            "k10 0,335,150,40",
            "k11 162,289,150,40",
            "k12 162,335,150,20",
        ]
    );
}

/// A columns subgrid: its item sizes the parent's `auto` column, and the
/// subgrid's items sit on the parent's columns.
#[test]
fn subgrid_columns_use_and_size_the_parent_tracks() {
    assert_eq!(
        boxes(13, 16),
        ["k13 0,397,100,5", "k14 110,397,330,5", "k15 450,397,50,5", "k16 110,402,60,5"]
    );
}

/// A subgrid in a subgrid, and the outer one's padding taken off its
/// first track only.
#[test]
fn nested_subgrids_reach_the_outer_tracks() {
    assert_eq!(
        boxes(17, 20),
        ["k17 7,417,43,5", "k18 55,417,60,5", "k19 120,417,70,5", "k20 195,417,80,5"]
    );
}

/// The parent's line names place the subgrid's items.
#[test]
fn subgrid_items_place_by_the_parent_line_names() {
    assert_eq!(boxes(21, 22), ["k21 50,432,130,5", "k22 0,437,50,5"]);
}

/// Subgrid in both axes: its items size the parent's rows alongside the
/// parent's own items.
#[test]
fn subgrid_in_both_axes_shares_the_parent_rows() {
    assert_eq!(boxes(23, 25), ["k23 0,452,120,25", "k24 0,492,120,15", "k25 120,452,120,40"]);
}

/// The parent's rows come from the subgrid items' laid-out heights, not
/// the estimates: a one-line flex row of four spans the estimate charges
/// four lines (80px; Chrome 20).
#[test]
fn subgrid_rows_follow_the_items_real_heights() {
    assert_eq!(
        boxes(26, 31),
        [
            "k26 0,517,200,100",
            "k27 0,617,200,20",
            "k28 0,637,200,20",
            "k29 210,517,200,20",
            "k30 210,617,200,20",
            "k31 210,637,200,20",
        ]
    );
}

/// css-grid-1 §8.5: items locked to a row (`grid-row` only, row flow) are
/// placed in step 1, before the auto-placement cursor walks, and do not
/// move it. Sparse: a `grid-row: 3` item leaves a later `grid-column: 1`
/// item and an auto item in row 1 (k32-k34); dense the same (k35-k37);
/// a definite-column item after an auto one stays in its row (k38-k40);
/// and a row-locked item takes column 1 ahead of an earlier auto item,
/// which moves the cursor past column 1 (k41-k43).
#[test]
fn row_locked_items_are_placed_before_the_cursor_walk() {
    assert_eq!(
        boxes(32, 43),
        [
            "k32 0,687,50,5",
            "k33 0,667,50,5",
            "k34 50,667,50,5",
            "k35 0,727,50,5",
            "k36 0,707,50,5",
            "k37 50,707,50,5",
            "k38 0,757,50,5",
            "k39 0,747,50,5",
            "k40 50,747,50,5",
            "k41 50,777,50,5",
            "k42 0,777,50,5",
            "k43 0,787,50,5",
        ]
    );
}
