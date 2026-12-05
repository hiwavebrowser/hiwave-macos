//! RO-TICK-FORCED-LAYOUT: a ResizeObserver whose target sits in a
//! `display: none` subtree (yahoo's search widget iframe) is polled with
//! `getComputedStyle` on every observer tick, and the engine ticks after
//! each layout it publishes. Today every such tick finds the target
//! unstyled (YAHOO-Y1) and forces a full build that styles the hidden
//! subtrees: one forced layout per relayout for as long as the page runs
//! (yahoo: ~31-41 a minute, ~2 s). The page's writes here touch only
//! visible boxes, so after the first walk nothing should be forced.
//! Runs in: the headless engine suite (`cargo test -p rustkit-engine --lib
//! --features headless ro_hidden_target_tests`), batch gate stage 1.

use super::*;

const PAGE: &str = "<html><head><style>body{margin:0}</style></head><body>\
    <div id=v style='width:100px;height:20px'></div>\
    <div id=h style='display:none'><iframe id=f style='width:300px;height:150px'></iframe></div>\
    </body></html>";

fn forced(engine: &Engine, view: EngineViewId) -> u64 {
    engine.relayout_stats(view).unwrap().forced_layouts
}

#[test]
fn a_resize_observer_on_a_hidden_target_does_not_force_a_layout_per_relayout() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds {
            x: 0,
            y: 0,
            width: 400,
            height: 200,
        })
        .expect("view");
    engine.load_html(view, PAGE).expect("load_html");
    engine
        .execute_script(
            view,
            "new ResizeObserver(function(){}).observe(document.getElementById('f')); 1",
        )
        .unwrap();
    // Let the first observation and the hidden walk it may ask for settle.
    for _ in 0..2 {
        engine
            .execute_script(
                view,
                "document.getElementById('v').style.width = '101px'; 1",
            )
            .unwrap();
    }
    let before = forced(&engine, view);
    let mut per_cycle = Vec::new();
    for i in 0..6 {
        let at = forced(&engine, view);
        engine
            .execute_script(
                view,
                &format!(
                    "document.getElementById('v').style.width = '{}px'; 1",
                    110 + i
                ),
            )
            .unwrap();
        per_cycle.push(forced(&engine, view) - at);
    }
    assert_eq!(
        forced(&engine, view) - before,
        0,
        "six writes to a visible box, each laid out by the engine, then an observer tick: \
         forced layouts per cycle {per_cycle:?}; the hidden walk lapses on a build no read preceded"
    );
}
