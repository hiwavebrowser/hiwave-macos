//! A point in the part of a box that its rounded corner cuts off is not on the
//! box (CSS Backgrounds 3 section 5.3): a click there goes to what is under it.
//! The answers for the plain boxes are Chromium's
//! (`tools/parity_oracle/hit_rounded_corner_cases.json`).

use super::*;

fn load(html: &str) -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
    engine.load_html(view, html).expect("load");
    (engine, view)
}

#[test]
fn a_rounded_corner_is_not_on_the_box() {
    let doc: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/hit_rounded_corner_cases.json")).expect("cases");
    for case in doc["cases"].as_array().expect("cases") {
        let text = |key: &str| case[key].as_str().expect("text");
        let (mut engine, view) = load(text("html"));
        let got = engine.execute_script(view, text("expr")).expect("script");
        assert_eq!(got, format!("String({:?})", text("chrome")), "{}", text("name"));
    }
}

/// The ids under the points, `-` for none.
fn under(engine: &mut Engine, view: EngineViewId, points: &str) -> String {
    engine
        .execute_script(
            view,
            &format!("{points}.map(function (p) {{ var e = document.elementFromPoint(p[0], p[1]); return e && e.id || '-'; }}).join(' ')"),
        )
        .expect("script")
}

/// What a rounded box with `overflow: hidden` clips away is not hit; without
/// the clip, a child that fills the corner is.
#[test]
fn a_child_in_the_corner_is_hit_only_where_it_shows() {
    let page = |css: &str| {
        format!(
            "<!doctype html><style>body{{margin:0}}#p{{width:100px;height:100px;border-radius:50%;{css}}}\
             #c{{height:100px}}</style><body id=b><div id=p><div id=c></div></div>"
        )
    };
    let (mut engine, view) = load(&page("overflow:hidden"));
    assert_eq!(under(&mut engine, view, "[[3,3],[97,97],[50,50],[50,2]]"), "String(\"b b c c\")");
    let (mut engine, view) = load(&page(""));
    assert_eq!(under(&mut engine, view, "[[3,3],[50,50]]"), "String(\"c c\")");
}

/// Each corner has its own radius, and a square one keeps its point.
#[test]
fn one_rounded_corner_leaves_the_others() {
    let (mut engine, view) =
        load("<!doctype html><style>body{margin:0}#t{width:80px;height:80px;border-radius:0 40px 0 0}</style><body id=b><div id=t></div>");
    assert_eq!(under(&mut engine, view, "[[1,1],[78,1],[78,78],[1,78]]"), "String(\"t b t t\")");
}
