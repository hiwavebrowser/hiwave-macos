//! A page with a frame runs its due timers together, as a page without one does: not one whole live turn
//! (images, observers, sheets, layout) for each timer (microsoft.com, replayed: 7.3 s of turns with frames
//! off, 15.0 s with one same-origin frame, for the same page).

use super::*;
use crate::engine_live::LIVE_SUBTURNS;
use crate::script_net_tests::serve_routes;

fn turns_for_200_timers(frames: bool) -> (u32, String) {
    let server = serve_routes(vec![
        ("/", "text/html", "<!doctype html><body><iframe id=f src=/c.html></iframe></body>".into()),
        ("/c.html", "text/html", "<!doctype html><p>c</p>".into()),
    ]);
    let config = EngineConfig { nested_contexts: frames, post_load_requests_live: true, ..EngineConfig::default() };
    let mut engine = Engine::new(config).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    for _ in 0..10 {
        rt.block_on(engine.pump_live(view, 20));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    engine
        .execute_script(
            view,
            "window.order = []; for (var i = 0; i < 200; i++) (function (i) { setTimeout(function () { \
               order.push(i); Promise.resolve().then(function () { order.push('m' + i); }); }, 5); })(i); 1",
        )
        .unwrap();
    LIVE_SUBTURNS.with(|n| n.set(0));
    // The turns are the measure, so the count of turns the 200 took is what differs, whatever the machine.
    let mut calls = 0;
    while engine.execute_script(view, "order.length === 400").unwrap() != "Boolean(true)" && calls < 400 {
        rt.block_on(engine.pump_live(view, 10));
        calls += 1;
    }
    let order = engine.execute_script(view, "order.slice(0, 6).join() + '/' + order.length").unwrap();
    (LIVE_SUBTURNS.with(|n| n.get()), order)
}

#[test]
fn a_page_with_a_frame_runs_its_due_timers_in_one_turn() {
    let (with, order) = turns_for_200_timers(true);
    // Each timer is a task of its own all the same: its microtasks run before the next one.
    assert!(order.contains("0,m0,1,m1,2,m2/400"), "{order}");
    // A few 16 ms slices at most on a slow machine; it was one turn a timer.
    assert!(with <= 40, "200 due timers took {with} live turns");
}
