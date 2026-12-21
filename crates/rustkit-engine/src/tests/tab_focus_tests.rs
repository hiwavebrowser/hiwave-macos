//! MULTI-VIEW-TABS (`tab_focus.rs`): a tab switch tells the page once per change, whichever
//! comes first, the tab's shown/hidden or the view's system focus. In the app the new view takes
//! the keyboard as it is shown, so its `Focused` can arrive before `TabFocus { focused: true }`
//! (and the old view's `Blurred` before its `TabFocus { focused: false }`). The page then heard
//! neither: real-window `vt_switch_keeps_page` "A's field heard focus when its tab was shown".

use super::*;

fn page(html: &str) -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 })
        .expect("view");
    engine.load_html(view, html).expect("load");
    (engine, view)
}

fn js(engine: &mut Engine, view: EngineViewId, script: &str) -> String {
    let value = engine.execute_script(view, script).expect("script");
    value.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&value).to_string()
}

const FIELD: &str = "<!doctype html><input id=f><script>window.log = [];\
     var f = document.getElementById('f');\
     ['focus', 'blur'].forEach(function (t) {\
       f.addEventListener(t, function () { log.push(t + ':f'); });\
       window.addEventListener(t, function (e) { if (e.target === window) log.push(t + ':window'); });\
     });\
     f.focus(); log.length = 0;</script>";

#[test]
fn a_switch_is_heard_when_the_system_focus_moves_first() {
    let (mut engine, view) = page(FIELD);
    let host = engine.views.get(&view).expect("view").viewhost_id;
    // Hidden: the view loses the keyboard before the app hides its tab.
    engine.handle_view_event(rustkit_viewhost::ViewEvent::Blurred { view_id: host });
    engine.set_tab_focus(view, false);
    assert_eq!(js(&mut engine, view, "String(log.join(' '))"), "blur:f blur:window");
    assert_eq!(js(&mut engine, view, "String(document.hasFocus())"), "false");
    // Shown: the view takes the keyboard before the app shows its tab.
    engine.handle_view_event(rustkit_viewhost::ViewEvent::Focused { view_id: host });
    engine.set_tab_focus(view, true);
    assert_eq!(js(&mut engine, view, "String(log.join(' '))"), "blur:f blur:window focus:window focus:f");
    assert_eq!(js(&mut engine, view, "String(document.hasFocus())"), "true");
    assert_eq!(js(&mut engine, view, "String(document.activeElement.id)"), "f");
}

#[test]
fn a_view_never_hidden_hears_nothing_from_its_tab() {
    let (mut engine, view) = page(FIELD);
    engine.set_tab_focus(view, true);
    assert_eq!(js(&mut engine, view, "String(log.join(' '))"), "");
}
