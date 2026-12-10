//! C2X-ROOT-CLASS-PAINT: a class written on `<html>` or `<body>` whose rules set only paint
//! properties (`.alt .z1 { color }`, the census2x elements pages' toggle phase) moves no box. A
//! geometry read after it answers from the published layout (no forced layout), and the relayout
//! when script settles restyles the written element's subtree and paints it without a layout.
//! Before, the read built and laid out the whole document and the relayout went
//! `full_reason=root_or_body`: about 0.8 s of each elements page's 46 ms phase in Chrome.
//!
//! A class whose rules set anything else (a width, a custom property), or a page with a selector
//! on the `class` attribute, keeps the build.
//!
//! Values: Chrome for Testing 148.0.7778.216, 400x200, the same pages.

use super::*;

fn engine_with(css: &str) -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 200 })
        .expect("view");
    let page = format!(
        "<html><head><style>{css}</style></head><body>\
         <div id=a class=z1 style='width:100px'>one <b id=b class=z2>two</b></div>\
         <span class='z1 z3' id=s style='display:inline-block'>three</span></body></html>"
    );
    engine.load_html(view, &page).expect("load_html");
    (engine, view)
}

fn read(engine: &mut Engine, view: EngineViewId, expr: &str) -> String {
    let value = engine.execute_script(view, &format!("String({expr})")).unwrap();
    value
        .strip_prefix("String(\"")
        .and_then(|v| v.strip_suffix("\")"))
        .unwrap_or(&value)
        .to_string()
}

fn stats(engine: &Engine, view: EngineViewId) -> RelayoutStats {
    engine.relayout_stats(view).unwrap().clone()
}

const COLOUR: &str = "body{margin:0} .z1{color:rgb(10,20,30)} .alt .z1{color:rgb(200,0,0)} \
    .alt .z2{background-color:rgb(0,0,200)} .z3{width:40px}";

/// Chrome: `100,40,rgb(200, 0, 0),rgb(0, 0, 200),rgb(200, 0, 0)`.
#[test]
fn a_root_class_that_switches_only_colours_forces_no_layout() {
    let (mut engine, view) = engine_with(COLOUR);
    let before = stats(&engine, view);
    engine
        .execute_script(
            view,
            "document.documentElement.classList.add('alt');\
             var a = document.getElementById('a'), s = document.getElementById('s');\
             window.__w = [a.offsetWidth, s.getBoundingClientRect().width].join();",
        )
        .unwrap();
    assert_eq!(read(&mut engine, view, "window.__w"), "100,40");
    let after = stats(&engine, view);
    assert_eq!(after.forced_layouts - before.forced_layouts, 0, "the class switches colours only: no box moves");
    assert!(after.relayouts > before.relayouts, "the engine still paints the write when script settles");
    assert_eq!(
        read(
            &mut engine,
            view,
            "[getComputedStyle(document.getElementById('a')).color, \
              getComputedStyle(document.getElementById('b')).backgroundColor, \
              getComputedStyle(document.getElementById('s')).color].join()"
        ),
        "rgb(200, 0, 0),rgb(0, 0, 200),rgb(200, 0, 0)"
    );
}

/// The relayout after the write builds the written root's subtree for its new styles and keeps the
/// laid-out boxes: a skipped layout, on the script short path, with no tree kept from before.
#[test]
fn the_relayout_after_it_paints_without_a_layout() {
    let (mut engine, view) = engine_with(COLOUR);
    let before = stats(&engine, view);
    engine
        .execute_script(view, "document.documentElement.classList.add('alt'); window.__h = document.getElementById('a').offsetWidth;")
        .unwrap();
    let after = stats(&engine, view);
    assert_eq!(
        after.layouts_skipped - before.layouts_skipped,
        1,
        "relayouts {}, script restyles {}, last miss {:?}",
        after.relayouts - before.relayouts,
        after.script_restyles - before.script_restyles,
        last_restyle_miss_for_test()
    );
    assert_eq!(after.script_restyles - before.script_restyles, 1);
}

/// The short path paints what the full rebuild paints, through two toggles.
#[test]
fn the_short_path_paints_what_the_full_rebuild_paints() {
    let lists = |on: bool| {
        set_script_restyle_for_test(on);
        let (mut engine, view) = engine_with(COLOUR);
        let mut out = Vec::new();
        for _ in 0..2 {
            engine
                .execute_script(view, "document.documentElement.classList.toggle('alt'); window.__h = document.getElementById('a').offsetWidth;")
                .unwrap();
            out.push(format!("{:?}", engine.views[&view].display_list.as_ref().expect("display list").commands));
        }
        set_script_restyle_for_test(true);
        out
    };
    let (short, full) = (lists(true), lists(false));
    for (i, (a, b)) in short.iter().zip(&full).enumerate() {
        assert!(a == b, "toggle {i}: the short path's display list differs from the full rebuild's");
    }
}

/// Chrome: `100,rgb(0, 128, 0)`.
#[test]
fn a_body_class_that_switches_only_a_colour_forces_no_layout() {
    let (mut engine, view) = engine_with("body{margin:0} .z1{color:rgb(10,20,30)} .dark .z1{color:rgb(0,128,0)}");
    let before = stats(&engine, view);
    engine
        .execute_script(view, "document.body.classList.add('dark'); window.__w = document.getElementById('a').offsetWidth;")
        .unwrap();
    assert_eq!(read(&mut engine, view, "window.__w"), "100");
    let after = stats(&engine, view);
    assert_eq!(after.forced_layouts - before.forced_layouts, 0);
    assert_eq!(after.layouts_skipped - before.layouts_skipped, 1, "last miss {:?}", last_restyle_miss_for_test());
    assert_eq!(read(&mut engine, view, "getComputedStyle(document.getElementById('a')).color"), "rgb(0, 128, 0)");
}

/// Chrome: `80,rgb(200, 0, 0)`. A rule naming the class sets a width: the read lays out.
#[test]
fn a_root_class_whose_rule_sets_a_width_still_lays_out() {
    let (mut engine, view) =
        engine_with("body{margin:0} .z1{color:rgb(10,20,30)} .alt .z1{color:rgb(200,0,0)} .alt .z3{width:80px}");
    let before = stats(&engine, view);
    engine
        .execute_script(
            view,
            "document.documentElement.classList.add('alt'); var s = document.getElementById('s');\
             window.__w = [s.offsetWidth, getComputedStyle(s).color].join();",
        )
        .unwrap();
    assert_eq!(read(&mut engine, view, "window.__w"), "80,rgb(200, 0, 0)");
    assert_eq!(stats(&engine, view).forced_layouts - before.forced_layouts, 1);
}

/// Chrome: `105,105,5px`. A selector on the `class` attribute can match on any class written, so
/// the class names alone do not say what the write switches.
#[test]
fn a_selector_on_the_class_attribute_keeps_the_layout() {
    let (mut engine, view) = engine_with(
        "body{margin:0} .z1{color:rgb(10,20,30)} .alt .z1{color:rgb(200,0,0)} html[class*=al] #a{padding-left:5px}",
    );
    let before = stats(&engine, view);
    engine
        .execute_script(
            view,
            "document.documentElement.classList.add('alt'); var a = document.getElementById('a');\
             window.__w = [a.offsetWidth, a.getBoundingClientRect().width, getComputedStyle(a).paddingLeft].join();",
        )
        .unwrap();
    assert_eq!(read(&mut engine, view, "window.__w"), "105,105,5px");
    assert_eq!(stats(&engine, view).forced_layouts - before.forced_layouts, 1);
}

/// A custom property is not paint: `--c` can be read by any property.
#[test]
fn a_root_class_that_sets_a_custom_property_still_lays_out() {
    let (mut engine, view) = engine_with("body{margin:0} #s{width:var(--w,40px)} .alt{--w:60px}");
    let before = stats(&engine, view);
    engine
        .execute_script(view, "document.documentElement.classList.add('alt'); window.__w = document.getElementById('s').offsetWidth;")
        .unwrap();
    assert_eq!(read(&mut engine, view, "window.__w"), "60");
    assert_eq!(stats(&engine, view).forced_layouts - before.forced_layouts, 1);
}

/// Chrome: `80`. The rule index is reused while the selectors stay the same; a CSSOM edit that
/// gives a colour-only rule a width keeps its selector, and the class it names switches layout now.
#[test]
fn a_declaration_edit_that_adds_a_width_makes_the_class_lay_out() {
    let (mut engine, view) = engine_with("body{margin:0} .z1{color:rgb(10,20,30)} .alt .z3{color:rgb(200,0,0)}");
    engine
        .execute_script(view, "document.styleSheets[0].cssRules[2].style.width = '80px'; window.__w0 = document.getElementById('s').offsetWidth;")
        .unwrap();
    let before = stats(&engine, view);
    engine
        .execute_script(view, "document.documentElement.classList.add('alt'); window.__w = document.getElementById('s').offsetWidth;")
        .unwrap();
    assert_eq!(read(&mut engine, view, "window.__w"), "80");
    assert_eq!(stats(&engine, view).forced_layouts - before.forced_layouts, 1);
}

/// The canvas takes the root's or body's background (css-backgrounds-3 §2.11.2): a root class that
/// switches the body's background colour paints the canvas as the full rebuild does.
#[test]
fn a_root_class_that_switches_the_body_background_paints_the_canvas() {
    let css = "body{margin:0;background-color:rgb(255,255,255)} .alt body{background-color:rgb(20,20,60)} \
               .alt .z1{color:rgb(240,240,240)}";
    let lists = |on: bool| {
        set_script_restyle_for_test(on);
        let (mut engine, view) = engine_with(css);
        engine
            .execute_script(view, "document.documentElement.classList.add('alt'); window.__h = document.getElementById('a').offsetWidth;")
            .unwrap();
        let skipped = engine.relayout_stats(view).unwrap().layouts_skipped;
        set_script_restyle_for_test(true);
        (format!("{:?}", engine.views[&view].display_list.as_ref().expect("display list").commands), skipped)
    };
    let ((short, skipped), (full, _)) = (lists(true), lists(false));
    assert!(skipped >= 1, "the short path ran");
    assert!(short == full, "the short path's display list differs from the full rebuild's");
}
