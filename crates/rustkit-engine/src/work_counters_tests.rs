//! P4 work counters part 2 (perf-measurement track): the engine's counts of a page load (style,
//! layout, display list), the same for the same page, and none with the counters off. Counts only:
//! no test here reads a clock.
//!
//! Runs in: `cargo test -p rustkit-engine --lib --features headless work_counters_tests` (the
//! headless engine suite, gate stage 1).

use super::*;
use crate::work_counters::{force_on_for_this_thread, work_counters, WorkCounters};

/// Twenty styled rows and a script that writes to one of them.
const PAGE: &str = "<!DOCTYPE html><html><head><style>\
    .row { margin: 2px; padding: 4px; background: #def; border: 1px solid #89a }\
    .row:nth-child(2n) { background: #fed }\
    </style></head><body>\
    <div id=list></div>\
    <script>\
    var list = document.getElementById('list');\
    for (var i = 0; i < 20; i++) { var d = document.createElement('div'); d.className = 'row';\
      d.textContent = 'row ' + i; list.appendChild(d); }\
    var objs = []; for (var j = 0; j < 500; j++) { objs.push({ j: j, s: 'x' + j }); }\
    </script></body></html>";

fn load_counted(page: &str) -> WorkCounters {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds::new(0, 0, 400, 300))
        .expect("headless view");
    let before = work_counters().expect("counting is on");
    engine.load_html(view, page).expect("load_html");
    engine.relayout(view).expect("relayout");
    work_counters().expect("counting is on").since(&before)
}

#[test]
fn a_page_load_counts_its_style_layout_display_list_and_script_work_the_same_each_time() {
    force_on_for_this_thread(true);
    // The first load warms what a process keeps across documents (the UA sheet, fonts, interned
    // names); the gate's runs are one process per case, so the next two are what it compares.
    load_counted(PAGE);
    let a = load_counted(PAGE);
    let b = load_counted(PAGE);
    force_on_for_this_thread(false);
    // The peak is a maximum since the thread started (one process per case in the gate), not a
    // difference: everything else must match.
    let unpeaked = |w: WorkCounters| WorkCounters {
        gc_peak_survivor_bytes: 0,
        ..w
    };
    assert_eq!(
        unpeaked(a),
        unpeaked(b),
        "the same page counted differently"
    );
    assert!(a.style_recalcs >= 1, "{a:?}");
    assert!(a.elements_restyled >= 20, "20 rows at least: {a:?}");
    assert!(a.layout_passes >= 1, "{a:?}");
    assert!(a.boxes_laid_out >= 20, "{a:?}");
    assert!(a.display_lists >= 1, "{a:?}");
    assert!(
        a.display_items >= 20,
        "a background per row at least: {a:?}"
    );
    // The interpreter's and the collector's counts are Boa's, on only with the flag in the
    // environment when the process starts (read once): this test forces the engine's counts on
    // for its thread alone, so they read 0 here. `rustkit-js`'s `work_counters` and
    // `work_counters_gc` pin them, and the P4 determinism receipt reads them end to end.
    if std::env::var_os("RUSTKIT_VM_STATS").is_none() {
        assert_eq!((a.bytecode_ops, a.gc_allocations), (0, 0), "{a:?}");
    }
}

#[test]
fn with_the_counters_off_there_are_none() {
    // The test binary runs without RUSTKIT_WORK_COUNTERS, and this thread does not force them on.
    assert_eq!(
        std::env::var_os("RUSTKIT_WORK_COUNTERS"),
        None,
        "run without the flag"
    );
    if std::env::var_os("RUSTKIT_VM_STATS").is_none() {
        assert_eq!(work_counters(), None);
    }
}
