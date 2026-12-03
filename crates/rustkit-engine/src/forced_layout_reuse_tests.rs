//! FORCED-LAYOUT-REUSE: a task that writes and then reads geometry builds
//! and lays out the document once. The read's forced layout builds it; the
//! relayout at the end of the task paints that tree instead of building the
//! same document again (census2x `elements-load-2x`, every mutate phase).
//!
//! Runs in: `cargo test -p rustkit-engine --lib --features headless forced_layout_reuse_tests`
//! (the headless engine suite, gate stage 1).

use super::*;
use crate::work_counters::{force_on_for_this_thread, work_counters, WorkCounters};

/// Forty rows, a fixed-width target, a control, a sticky bar and an element
/// scroller. Every rule a test below switches on is here from the start.
const PAGE: &str = "<!doctype html><html><head><style id=s>\
    body { margin: 0 } .row { height: 10px; margin: 1px } .alt .row { color: red }\
    #stick { position: sticky; top: 0; height: 10px }\
    #t { width: 100px; height: 10px }\
    @media (max-width: 350px) { #t { width: 53px } }\
    #t:hover { width: 54px }\
    #f { width: 100px } #f:focus { width: 55px }\
    #box { height: 30px; overflow: auto } #box div { height: 100px }\
    .tr { transition: width 1s linear }\
    </style></head><body><div id=stick></div><div id=t></div><input id=f><div id=box><div></div></div>\
    <div id=list></div><div style='height: 2000px'></div>\
    <script>for (var i = 0; i < 40; i++) { var d = document.createElement('div'); d.className = 'row';\
      d.textContent = 'row ' + i; document.getElementById('list').appendChild(d); }</script>\
    </body></html>";

/// A write the forced read and the frame both build in full (a class on the
/// root restyles the document), then the read.
const WRITE_READ: &str = "document.documentElement.classList.toggle('alt'); window.__h = document.body.offsetHeight;";

fn engine_with(page: &str) -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
        .expect("view");
    engine.load_html(view, page).expect("load_html");
    (engine, view)
}

fn counted(engine: &mut Engine, view: EngineViewId, script: &str) -> WorkCounters {
    let before = work_counters().expect("counting is on");
    engine.execute_script(view, script).expect("script");
    work_counters().expect("counting is on").since(&before)
}

/// A number script reads from the view as laid out now.
fn number(engine: &mut Engine, view: EngineViewId, expr: &str) -> f64 {
    let value = engine.execute_script(view, &format!("String({expr})")).unwrap();
    let text = value
        .strip_prefix("String(\"")
        .and_then(|v| v.strip_suffix("\")"))
        .unwrap_or(&value)
        .to_string();
    text.parse().unwrap_or_else(|_| panic!("{expr} read {value}"))
}

#[test]
fn a_write_then_a_forced_read_then_the_frame_build_the_document_once() {
    let (mut engine, view) = engine_with(PAGE);
    force_on_for_this_thread(true);
    // What one build of this document restyles: a task that writes and does not read.
    let write_only = counted(&mut engine, view, "document.documentElement.classList.toggle('alt');");
    let write_read = counted(&mut engine, view, WRITE_READ);
    force_on_for_this_thread(false);
    assert_eq!(write_only.layout_passes, 1, "{write_only:?}");
    assert!(write_only.elements_restyled >= 40, "the whole document: {write_only:?}");
    assert_eq!(
        (write_read.layout_passes, write_read.elements_restyled),
        (1, write_only.elements_restyled),
        "the read's layout is the frame's: {write_read:?}"
    );
    assert_eq!(write_read.display_lists, 1, "{write_read:?}");
    // What is painted is the document as written: the second toggle took `alt` off again.
    assert_eq!(
        number(&mut engine, view, "document.documentElement.classList.contains('alt') ? 1 : 0"),
        0.0
    );
    let row_color = engine
        .execute_script(view, "getComputedStyle(document.querySelector('.row')).color")
        .unwrap();
    assert!(row_color.contains("rgb(0, 0, 0)"), "{row_color}");
}
