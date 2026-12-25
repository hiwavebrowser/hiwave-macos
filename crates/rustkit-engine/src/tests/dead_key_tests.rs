//! Option+e with nothing editable focused: the page hears `keydown` and `keyup` with `key` "Dead", and nothing is
//! composed, typed or done. Until then the app dropped a key without text, and a page's Option+e shortcut was dead.
//! Chrome 148's answers: docs/diagnostics/2026-12-25/dead_keys_cft148.txt.

use super::*;

const PAGE: &str = "<!DOCTYPE html><input id=f><button id=b>b</button><select id=s><option>1<option>2</select>\
    <div style='height:3000px'></div><script>var log = [];\
    ['keydown','keypress','keyup','compositionstart','compositionupdate','compositionend','textInput','beforeinput','input','click']\
    .forEach(function (t) { addEventListener(t, function (e) {\
      log.push([t, e.target.localName, e.key, e.code, e.keyCode, e.which, e.charCode,\
        (e.altKey ? 'alt' : '') + (e.shiftKey ? 'shift' : '') + (e.ctrlKey ? 'ctrl' : '') + (e.metaKey ? 'meta' : ''),\
        e.isComposing, e.isTrusted].join(',')); }, true); });</script>";
const ALT: (bool, bool, bool) = (false, false, true);

fn page() -> (Engine, EngineViewId) {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    engine.load_html(view, PAGE).expect("load");
    (engine, view)
}

fn read(engine: &mut Engine, view: EngineViewId, script: &str) -> String {
    let got = engine.execute_script(view, script).expect("script");
    got.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&got).to_string()
}

fn heard(engine: &mut Engine, view: EngineViewId) -> String {
    read(engine, view, "log.splice(0).join(' ')")
}

#[test]
fn a_dead_key_is_a_keydown_and_a_keyup_named_dead() {
    let (mut engine, view) = page();
    for (code, key_code) in [("KeyE", 69), ("KeyN", 78), ("KeyU", 85), ("KeyI", 73), ("Backquote", 192), ("Equal", 187), ("Digit6", 54)] {
        engine.handle_dead_key(view, code, false, ALT);
        engine.handle_dead_key(view, code, true, ALT);
        let one = |t: &str| format!("{t},body,Dead,{code},{key_code},{key_code},0,alt,false,true");
        assert_eq!(heard(&mut engine, view), format!("{} {}", one("keydown"), one("keyup")));
    }
    engine.handle_dead_key(view, "KeyE", false, (false, true, false));
    assert_eq!(heard(&mut engine, view), "keydown,body,Dead,KeyE,69,69,0,shift,false,true");
    assert_eq!(engine.get_scroll_offset(view).expect("offset"), (0.0, 0.0));
}

/// A letter's own events are as before.
#[test]
fn the_key_after_a_dead_key_is_a_plain_key() {
    let (mut engine, view) = page();
    engine.handle_dead_key(view, "KeyE", false, ALT);
    engine.handle_dead_key(view, "KeyE", true, ALT);
    heard(&mut engine, view);
    engine.handle_text_key(view, 0, "e", false, false, false);
    engine.handle_key_up(view, 0, "e", false, false, false);
    assert_eq!(
        heard(&mut engine, view),
        "keydown,body,e,,69,69,0,,false,true keypress,body,e,,101,101,101,,false,true keyup,body,e,,69,69,0,,false,true"
    );
}

/// The window may send the key a moment after the page moved its focus into a field: it still types nothing there.
#[test]
fn a_dead_key_types_nothing_and_activates_nothing_whatever_has_the_focus() {
    let (mut engine, view) = page();
    for id in ["f", "b"] {
        read(&mut engine, view, &format!("document.getElementById('{id}').focus(); ''"));
        engine.handle_dead_key(view, "KeyE", false, ALT);
        engine.handle_dead_key(view, "KeyE", true, ALT);
        let heard = heard(&mut engine, view);
        let kinds: Vec<&str> = heard.split(' ').map(|e| e.split(',').next().unwrap()).collect();
        assert_eq!(kinds, ["keydown", "keyup"], "#{id}: {heard}");
    }
    assert_eq!(read(&mut engine, view, "f.value"), "");
}

/// As a letter held while its tab is hidden: the release goes to the tab now shown, so the page hears it here, once.
#[test]
fn a_tab_hidden_with_a_dead_key_down_hears_its_release() {
    let (mut engine, view) = page();
    engine.handle_dead_key(view, "KeyE", false, ALT);
    heard(&mut engine, view);
    engine.set_tab_focus(view, false);
    assert_eq!(heard(&mut engine, view), "keyup,body,Dead,KeyE,69,69,0,,false,true");
    engine.set_tab_focus(view, true);
    engine.set_tab_focus(view, false);
    assert_eq!(heard(&mut engine, view), "");
}
