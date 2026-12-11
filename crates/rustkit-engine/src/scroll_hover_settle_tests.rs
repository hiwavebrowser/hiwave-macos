//! SCROLL-LAG-4: `:hover` waits for a wheel scroll to settle, as in Chromium.
//!
//! The scroll moves content under a pointer that does not move. Before this, every frame of the
//! scroll hit-tested the pointer again (`update_hover_after_layout`), so `:hover` and the boundary
//! events changed on every step. On yahoo that meant about 1,100 restyles a late frame and hover-driven
//! full rebuilds. Chromium leaves hover alone while a scroll is latched to a gesture or animating
//! (`PaintLayerScrollableArea::ProcessDeferredScrollEvents` calls `OnScrollFinished` only when
//! `!HasRunningAnimation() && !IsLatchedForGestureScroll()`). `ScrollableArea::OnScrollFinished`
//! marks hover dirty, and the next frame (`WebFrameWidgetImpl::BeginMainFrame` calling
//! `RecomputeMouseHoverStateIfNeeded`) hit-tests the pointer once. A wheel without phases (a mouse)
//! ends its gesture `kDefaultMouseWheelLatchingTransaction` (500 ms) after its last event
//! (`content/browser/renderer_host/input/mouse_wheel_phase_handler.h`). A trackpad gesture ends with
//! its last event: the phase-ended event, or its momentum's end, which Chromium waits up to 100 ms
//! for (`max_time_between_phase_ended_and_momentum_phase_began_`). The engine is not told the
//! phase-ended event, so a trackpad gesture settles 100 ms after its last step.
//!
//! A click or a real pointer move during the scroll still hit-tests where the pointer is.
//!
//! Run by `cargo test -p rustkit-engine --features headless --lib scroll_hover_settle` (the engine
//! lib suite in the batch gate).

use super::*;

const PAGE: &str = r##"<html><head><style>
  body { margin: 0; }
  .r { height: 30px; background: #eee; }
  .r:hover { background: #0f0; }
</style></head><body>
<div id="list"></div>
<script>
  var list = document.getElementById('list');
  for (var i = 0; i < 60; i++) {
    var d = document.createElement('div');
    d.className = 'r';
    d.id = 'r' + i;
    d.textContent = 'row ' + i;
    list.appendChild(d);
  }
  window.log = [];
  ['mouseover', 'click'].forEach(function (t) {
    document.addEventListener(t, function (e) {
      if (e.target.nodeType === 1 && e.target.id) log.push(t + ' ' + e.target.id);
    }, true);
  });
</script>
</body></html>"##;

/// Over `#r3` (y 90..120) while the page is not scrolled.
const POINTER: (f32, f32) = (50.0, 100.0);

fn page() -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine.create_headless_view(Bounds::new(0, 0, 400, 300)).expect("headless view");
    engine.load_html(id, PAGE).expect("load_html");
    engine.mouse_move_at_point(id, POINTER.0, POINTER.1);
    frame(&mut engine, id);
    take_log(&mut engine, id);
    assert_eq!(hovered(&mut engine, id), "r3");
    (engine, id)
}

fn js(engine: &mut Engine, id: EngineViewId, script: &str) -> String {
    let out = engine.execute_script(id, script).expect("script");
    out.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&out).to_string()
}

fn take_log(engine: &mut Engine, id: EngineViewId) -> Vec<String> {
    let joined = js(engine, id, "String(window.log.splice(0).join('|'))");
    joined.split('|').filter(|l| !l.is_empty()).map(str::to_string).collect()
}

/// The rows painted in their `:hover` background.
fn hovered(engine: &mut Engine, id: EngineViewId) -> String {
    js(
        engine,
        id,
        "String(Array.prototype.filter.call(document.querySelectorAll('.r'), function (r) { \
           return getComputedStyle(r).backgroundColor === 'rgb(0, 255, 0)'; }).map(function (r) { return r.id; }).join())",
    )
}

fn frame(engine: &mut Engine, id: EngineViewId) {
    engine.render_view(id).expect("render");
}

fn live_turn(engine: &mut Engine, id: EngineViewId) -> LivePump {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(engine.pump_live(id, 16))
}

fn relayouts(engine: &Engine, id: EngineViewId) -> u32 {
    engine.relayout_stats(id).expect("view").relayouts
}

/// Ten wheel steps of 15 px down (150 px: `#r8` comes under the pointer), a frame after each.
fn scroll(engine: &mut Engine, id: EngineViewId, gesture: bool) {
    for i in 0..10 {
        engine.wheel_phase_at(id, POINTER.0, POINTER.1, 0.0, -15.0, gesture, gesture && i == 0).expect("wheel");
        frame(engine, id);
    }
    assert_eq!(engine.views[&id].scroll_offset.1, 150.0, "the page scrolled");
}

fn sleep_ms(ms: u64) {
    std::thread::sleep(std::time::Duration::from_millis(ms));
}

#[test]
fn a_trackpad_scroll_under_a_still_pointer_restyles_nothing_until_it_settles() {
    let (mut engine, id) = page();
    let before = relayouts(&engine, id);
    scroll(&mut engine, id, true);
    assert_eq!(relayouts(&engine, id), before, "no restyle while the gesture scrolls");
    assert_eq!(hovered(&mut engine, id), "r3", "hover holds during the scroll");
    assert_eq!(take_log(&mut engine, id), Vec::<String>::new(), "no boundary events during the scroll");
    sleep_ms(150);
    frame(&mut engine, id);
    assert_eq!(hovered(&mut engine, id), "r8", "one hover update after it settles");
    assert_eq!(take_log(&mut engine, id), vec!["mouseover r8".to_string()]);
    assert_eq!(relayouts(&engine, id), before + 1, "one pointer restyle");
}

#[test]
fn a_mouse_wheel_scroll_settles_500_ms_after_its_last_step() {
    let (mut engine, id) = page();
    scroll(&mut engine, id, false);
    sleep_ms(150);
    frame(&mut engine, id);
    assert_eq!(hovered(&mut engine, id), "r3", "a wheel without phases is still latched at 150 ms");
    sleep_ms(450);
    frame(&mut engine, id);
    assert_eq!(hovered(&mut engine, id), "r8");
}

#[test]
fn the_live_loop_wakes_to_settle_hover() {
    let (mut engine, id) = page();
    scroll(&mut engine, id, true);
    let pump = live_turn(&mut engine, id);
    let wait = pump.next_timer_ms.expect("a wake for the hover update");
    assert!(wait <= 100, "woken no later than the settle ({wait} ms)");
    sleep_ms(wait + 20);
    live_turn(&mut engine, id);
    assert_eq!(hovered(&mut engine, id), "r8");
}

#[test]
fn a_click_during_the_scroll_hits_what_is_under_the_pointer_now() {
    let (mut engine, id) = page();
    scroll(&mut engine, id, true);
    engine.click_at_point(id, POINTER.0, POINTER.1);
    let log = take_log(&mut engine, id);
    assert!(log.contains(&"click r8".to_string()), "the click's target is the row under the pointer: {log:?}");
}
