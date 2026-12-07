//! MIN-HEIGHT-PERCENT-BASE: a percentage `min-height` resolves against the
//! containing block's height (CSS 2.1 §10.7), and against nothing when that
//! height is not definite (it is then 0). The engine resolved it against the
//! viewport: `min-height: 50%` under a 200px parent came out 300 tall in a
//! 600px view (400 in an 800px one), and under an auto-height parent too.
//!
//! Expected numbers: Chrome for Testing 148.0.7778.216, headless, an 800x600
//! view, `getBoundingClientRect` top and height of each box in the page
//! below.

use super::*;

const PAGE: &str = "<!doctype html><body style='margin:0'>\
<div style='height:200px'><div id=a style='min-height:50%'>x</div></div>\
<div style='height:200px'><div id=b style='display:flex;min-height:50%'><div id=bi>x</div></div></div>\
<div style='height:200px'><div id=c style='display:flex;flex-direction:column;min-height:50%'><div id=ci style='flex:1'>x</div></div></div>\
<div style='height:200px;display:flex;flex-direction:column'><div id=d style='min-height:50%'>x</div></div>\
<div style='height:200px'><div id=e style='display:flex;min-height:50%;align-items:stretch'><div id=ei>x</div></div></div>\
<div style='height:200px'><div id=f style='display:grid;min-height:50%'><div id=fi>x</div></div></div>\
<div><div id=g style='min-height:50%'>x</div></div>\
</body>";

const CHROME: &str = "a:0:100 b:200:100 bi:200:100 c:400:100 ci:400:100 d:600:100 e:800:100 ei:800:100 f:1000:100 fi:1000:100 g:1200:18";

#[test]
fn a_percent_min_height_resolves_against_the_parents_height() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 })
        .expect("view");
    engine.load_html(view, PAGE).expect("load");
    let got = engine
        .execute_script(
            view,
            "String(['a','b','bi','c','ci','d','e','ei','f','fi','g'].map(function (i) { \
             var r = document.getElementById(i).getBoundingClientRect(); \
             return i + ':' + Math.round(r.top) + ':' + Math.round(r.height); }).join(' '))",
        )
        .expect("script");
    let got = got.trim_start_matches("String(\"").trim_end_matches("\")");
    let wrong: Vec<String> = CHROME
        .split(' ')
        .zip(got.split(' '))
        .filter(|(c, g)| c != g)
        .map(|(c, g)| format!("chrome {c} here {g}"))
        .collect();
    assert!(wrong.is_empty(), "{}\n{got}", wrong.join("\n"));
}
