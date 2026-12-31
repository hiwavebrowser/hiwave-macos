//! RO-TICK-FORCED-LAYOUT: a ResizeObserver whose target sits in a
//! `display: none` subtree (yahoo's search widget iframe) is polled with
//! `getComputedStyle` on every observer tick, and the engine ticks after
//! each layout it publishes. Such a tick finds the target unstyled (YAHOO-Y1)
//! after each build and has it styled, beside the layout there is: it must not
//! force a layout (yahoo: ~31-41 forced a minute, ~2 s). What the read styles,
//! and that later builds style nothing for it, is `hidden_style_read_tests`'.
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
    // Let the first observation settle.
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
         forced layouts per cycle {per_cycle:?}"
    );
}

/// A style read while the target was hidden must not hold back a real size change:
/// a hidden observed target that is shown reports its new content box in the
/// task that showed it. Chrome 148.0.7778.216 (tools: a ResizeObserver on this
/// page's iframe, then `#h` shown, two animation frames later):
/// `0x0/0x0,300x150/304x154` (contentRect / borderBoxSize). The content box
/// is asserted here; the missing first `0x0` observation of a hidden target
/// and the iframe's 2px default border in borderBoxSize are rows of their own.
#[test]
fn a_hidden_observed_target_that_is_shown_reports_its_new_content_box() {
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
            "window.__sizes = []; new ResizeObserver(function (es) { es.forEach(function (e) { \
             window.__sizes.push(e.contentRect.width + 'x' + e.contentRect.height); }); })\
             .observe(document.getElementById('f')); 1",
        )
        .unwrap();
    // Builds with no hidden read in between, then shown.
    for i in 0..11 {
        engine
            .execute_script(
                view,
                &format!(
                    "document.getElementById('v').style.width = '{}px'; 1",
                    120 + i
                ),
            )
            .unwrap();
    }
    engine
        .execute_script(
            view,
            "document.getElementById('h').style.display = 'block'; 1",
        )
        .unwrap();
    let sizes = engine
        .execute_script(view, "String(window.__sizes[window.__sizes.length - 1])")
        .unwrap();
    assert_eq!(
        sizes, "String(\"300x150\")",
        "the shown iframe's content box (Chrome: 300x150)"
    );
}
