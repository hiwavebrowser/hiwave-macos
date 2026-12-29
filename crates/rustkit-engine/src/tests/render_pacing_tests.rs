use super::*;
use std::time::{Duration, Instant};

#[test]
fn deferred_render_coalesces_multiple_relayouts_into_one_present() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds::new(0, 0, 640, 480))
        .expect("headless view");
    engine
        .load_html(view, "<!doctype html><div id='a'>hello</div>")
        .expect("load_html");

    let before = engine.views.get(&view).unwrap().frames_presented;
    let unchanged_before = engine.views.get(&view).unwrap().frames_unchanged;
    engine.begin_defer_render(view);
    // Nested scopes remain deferred until the outermost scope closes.
    engine.begin_defer_render(view);
    engine
        .execute_script(view, "document.getElementById('a').textContent = 'one';")
        .expect("script 1");
    engine.relayout(view).expect("relayout 1");
    engine
        .execute_script(view, "document.getElementById('a').textContent = 'two';")
        .expect("script 2");
    engine.relayout(view).expect("relayout 2");
    engine.end_defer_render(view);
    assert_eq!(
        engine.views.get(&view).unwrap().frames_presented,
        before,
        "inner end_defer_render must not present while outer scope is active"
    );
    assert_eq!(
        engine.views.get(&view).unwrap().frames_unchanged,
        unchanged_before,
        "inner end_defer_render must not evaluate same_frame while deferred"
    );
    engine
        .execute_script(view, "document.getElementById('a').textContent = 'three';")
        .expect("script 3");
    engine.relayout(view).expect("relayout 3");
    let gen_after_relayouts = engine.views.get(&view).unwrap().frame_generation;
    engine.end_defer_render(view);

    let after = engine.views.get(&view).unwrap().frames_presented;
    assert_eq!(
        after,
        before + 1,
        "three relayouts inside one deferred scope must coalesce to a single present"
    );
    assert_eq!(
        engine.latest_commit(view).map(|c| c.generation),
        Some(gen_after_relayouts),
        "coalesced present must publish the latest frame generation"
    );
}

#[test]
fn idle_park_wait_respects_caps_and_wakes_immediately_on_command() {
    assert_eq!(
        page_protocol::content_turn_wait_capped(None, 50),
        Duration::from_millis(50)
    );
    assert_eq!(
        page_protocol::content_turn_wait_capped(None, 2_000),
        Duration::from_millis(2_000)
    );
    assert_eq!(
        page_protocol::content_turn_wait_capped(Some(1_000), 2_000),
        Duration::from_millis(1_000)
    );
    assert_eq!(
        page_protocol::content_turn_wait_capped(Some(0), 2_000),
        Duration::from_millis(2)
    );

    let page = content_thread::ContentThread::spawn(
        EngineBuilder::new(),
        Bounds::new(0, 0, 320, 240),
    )
    .expect("spawn content thread");
    let load_rx = page.load_html("<!doctype html><p>idle</p>");
    load_rx
        .blocking_recv()
        .expect("load_html channel open")
        .expect("load_html ok");

    // Let the content thread enter its 2 s idle park, then verify a command
    // wakes it immediately via `cmd_wake` rather than waiting for the park cap.
    std::thread::sleep(Duration::from_millis(120));
    let started = Instant::now();
    let eval_rx = page.eval("1 + 1");
    let answer = eval_rx
        .blocking_recv()
        .expect("eval channel open")
        .expect("eval ok");
    assert!(
        answer == "2" || answer == "Number(2.0)",
        "unexpected eval answer: {answer}"
    );
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "command must wake an idle-parked content thread immediately, took {:?}",
        started.elapsed()
    );
}
