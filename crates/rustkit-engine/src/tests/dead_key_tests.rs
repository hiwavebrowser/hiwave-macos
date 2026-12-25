//! Option+e with no text field to compose in: the page hears `keydown` and `keyup` with `key` "Dead", and nothing is
//! composed, typed or done. Until then the app dropped a key without text, and a page's Option+e shortcut was dead.
//! Chrome 148's answers: docs/diagnostics/2026-12-25/dead_keys_cft148.txt, and dead_keys_editing_cft148.txt beside it.

use super::*;
use crate::script_net_tests::serve_routes;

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

/// `keyCode` of the press and of the release. Where text is edited Chrome's `keydown` says 229, "the input method has
/// it", so that an editor does not take the start of an é for its Alt+E command; its `keyup` says 69.
fn key_codes(engine: &mut Engine, view: EngineViewId, what: &str) -> String {
    heard(engine, view);
    engine.handle_dead_key(view, "KeyE", false, ALT);
    engine.handle_dead_key(view, "KeyE", true, ALT);
    let heard = heard(engine, view);
    let events: Vec<Vec<&str>> = heard.split(' ').map(|e| e.split(',').collect()).collect();
    assert!(events.iter().all(|e| e[2] == "Dead" && e[3] == "KeyE"), "{what}: {heard}");
    events.iter().map(|e| e[4]).collect::<Vec<_>>().join(" ")
}

#[test]
fn where_text_is_edited_the_press_has_the_input_methods_key_code() {
    let mut wrong = Vec::new();
    for (body, focus, want) in [
        ("<div id=t contenteditable>a</div>", "t.focus()", "229 69"),
        ("<div id=t contenteditable=plaintext-only>a</div>", "t.focus()", "229 69"),
        ("<div contenteditable><a id=t href=x>a</a></div>", "t.focus()", "229 69"),
        ("<p>a</p>", "document.designMode = 'on'", "229 69"),
        ("<p>a</p>", "document.designMode = 'on'; document.designMode = 'off'", "69 69"),
        ("<input id=t>", "t.focus()", "229 69"),
        ("<textarea id=t></textarea>", "t.focus()", "229 69"),
        ("<div contenteditable>a<button id=t contenteditable=false>b</button></div>", "t.focus()", "69 69"),
        ("<input id=t readonly value=a>", "t.focus()", "69 69"),
        ("<input id=t type=checkbox>", "t.focus()", "69 69"),
        ("<button id=t>b</button><div contenteditable>a</div>", "t.focus()", "69 69"),
        ("<div contenteditable>a</div>", "0", "69 69"),
    ] {
        let (mut engine, view) = page();
        let script = format!("document.body.insertAdjacentHTML('afterbegin', \"{body}\"); var t = document.getElementById('t'); {focus}; ''");
        read(&mut engine, view, &script);
        let got = key_codes(&mut engine, view, body);
        if got != want {
            wrong.push(format!("{body} with {focus}: {got}, Chrome {want}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Frames get no keys here, the page with the frame does (Chrome's hears nothing then). It hears 229 when the frame has
/// the focus and edits text, or may have it: a click into a frame does not tell this page.
#[test]
fn an_editor_in_a_frame_counts_as_one() {
    let mut wrong = Vec::new();
    for (frame, focus, want) in [
        ("<body contenteditable>a", "f.focus()", "229 69"),
        ("<div id=t contenteditable>a</div>", "f.contentDocument.getElementById('t').focus()", "229 69"),
        ("<p>a</p>", "f.contentDocument.designMode = 'on'; f.focus()", "229 69"),
        ("<p>a</p>", "f.contentDocument.designMode = 'on'", "229 69"),
        ("<button id=t>b</button>", "f.contentDocument.getElementById('t').focus(); f.focus()", "69 69"),
        ("<body contenteditable>a", "b.focus()", "69 69"),
    ] {
        let top = format!("{}<button id=b>b</button><iframe id=f src=/frame></iframe>", PAGE.replace("<input id=f><button id=b>b</button>", ""));
        let server = serve_routes(vec![("/", "text/html", top), ("/frame", "text/html", format!("<!DOCTYPE html>{frame}"))]);
        let config = EngineConfig { nested_contexts: true, post_load_requests_live: true, ..EngineConfig::default() };
        let mut engine = Engine::new(config).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
        let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(engine.load_url(view, url)).expect("load_url");
        for _ in 0..10 {
            rt.block_on(engine.pump_live(view, 20));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let script = format!("var f = document.getElementById('f'), b = document.getElementById('b'); {focus}; String(!!f.contentDocument.body)");
        assert_eq!(read(&mut engine, view, &script), "true", "the frame {frame} is there");
        let got = key_codes(&mut engine, view, frame);
        if got != want {
            wrong.push(format!("{frame} with {focus}: {got}, wanted {want}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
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

/// Option let go before the letter: the release is the letter's own, and the hidden tab has nothing left to release.
#[test]
fn a_dead_key_released_as_its_letter_is_not_released_again_when_the_tab_is_hidden() {
    let (mut engine, view) = page();
    engine.handle_dead_key(view, "KeyE", false, ALT);
    engine.handle_key_up(view, 0, "e", false, false, false);
    assert_eq!(heard(&mut engine, view), "keydown,body,Dead,KeyE,69,69,0,alt,false,true keyup,body,e,,69,69,0,,false,true");
    engine.set_tab_focus(view, false);
    assert_eq!(heard(&mut engine, view), "");
}
