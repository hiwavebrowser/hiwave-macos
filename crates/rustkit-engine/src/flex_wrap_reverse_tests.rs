//! FLEX-WRAP-REVERSE-ROWS: under `flex-wrap: wrap-reverse` a row flex
//! container's lines run from the cross-end up (css-flexbox-1 §5.2): the
//! first line sits at the bottom, `align-content` and `align-items`
//! swap cross-start and cross-end. RustKit stacked them top-down like
//! `wrap`. A column case and margin cases (physical margins, auto margins)
//! are checked too.
//!
//! Expected values are getBoundingClientRect, relative to each container,
//! in Chrome for Testing 148.0.7778.216 on this markup (2026-12-07).

use super::*;

fn eval(page: &str, script: &str) -> String {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 })
        .expect("view");
    engine.load_html(view, page).expect("load");
    let got = engine.execute_script(view, script).expect("script");
    got.trim_start_matches("String(\"").trim_end_matches("\")").to_string()
}

const PAGE: &str = "<!doctype html><body style=\"margin:0\"><style>.f{display:flex;flex-wrap:wrap-reverse;width:30px;margin-bottom:10px} .f i{display:block;width:20px}</style><div class=f id=c1><i style=\"height:10px\"></i><i style=\"height:30px\"></i></div><div class=f id=c2 style=\"height:100px\"><i style=\"height:10px\"></i><i style=\"height:30px\"></i></div><div class=f id=c3 style=\"height:100px;align-content:center\"><i style=\"height:10px\"></i><i style=\"height:30px\"></i></div><div class=f id=c4 style=\"height:100px;align-content:space-between\"><i style=\"height:10px\"></i><i style=\"height:30px\"></i><i style=\"height:5px\"></i></div><div class=f id=c5 style=\"width:50px;align-items:flex-start\"><i style=\"height:10px\"></i><i style=\"height:30px\"></i><i style=\"height:5px\"></i></div><div class=f id=c6 style=\"width:50px;align-items:flex-end\"><i style=\"height:10px\"></i><i style=\"height:30px\"></i><i style=\"height:5px\"></i></div><div class=f id=c7 style=\"width:50px\"><i style=\"height:10px\"></i><i style=\"height:30px\"></i><i style=\"height:5px\"></i></div><div class=f id=c8 style=\"width:50px;flex-direction:row-reverse\"><i style=\"height:10px\"></i><i style=\"height:30px\"></i><i style=\"height:5px\"></i></div><div class=f id=c9 style=\"width:50px;height:100px;align-content:stretch\"><i style=\"height:10px\"></i><i style=\"height:30px\"></i><i style=\"height:5px\"></i></div><div class=f id=d1 style=\"flex-direction:column;height:30px;width:50px\"><i style=\"height:20px;width:10px\"></i><i style=\"height:20px;width:15px\"></i></div><div class=f id=d2 style=\"width:50px\"><i style=\"height:10px;margin:3px 0 7px\"></i><i style=\"height:30px\"></i><i style=\"height:5px;margin-top:4px\"></i></div><div class=f id=d3 style=\"width:50px;align-items:center\"><i style=\"height:10px;margin-top:auto\"></i><i style=\"height:30px\"></i><i style=\"height:5px;margin-bottom:auto\"></i></div>";

#[test]
fn wrap_reverse_lines_stack_from_the_cross_end_as_in_chrome() {
    let got = eval(
        PAGE,
        "Array.prototype.map.call(document.querySelectorAll('.f'), function (c) { var r = c.getBoundingClientRect();          return c.id + ' h' + r.height + ' ' + Array.prototype.map.call(c.children, function (i) { var q = i.getBoundingClientRect();          return (q.x - r.x) + ',' + (q.y - r.y) + ',' + q.height; }).join(' '); }).join('|')",
    );
    let chrome = [
        "c1 h40 0,30,10 0,0,30",
        "c2 h100 0,90,10 0,30,30",
        "c3 h100 0,60,10 0,30,30",
        "c4 h100 0,90,10 0,32.5,30 0,0,5",
        "c5 h35 0,25,10 20,5,30 0,0,5",
        "c6 h35 0,5,10 20,5,30 0,0,5",
        "c7 h35 0,25,10 20,5,30 0,0,5",
        "c8 h35 30,25,10 10,5,30 30,0,5",
        "c9 h100 0,90,10 20,70,30 0,32.5,5",
        "d1 h30 40,0,20 12.5,0,20",
        "d2 h39 0,22,10 20,9,30 0,4,5",
        "d3 h35 0,25,10 20,5,30 0,0,5",
    ];
    let off: Vec<String> = got
        .split('|')
        .zip(chrome.iter())
        .filter(|(g, c)| g != *c)
        .map(|(g, c)| format!("{g}, Chrome {c}"))
        .collect();
    assert!(off.is_empty(), "wrap-reverse rows off Chrome:\n{}", off.join("\n"));
}
