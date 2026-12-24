//! Where `autofocus` puts the focus, on the pages of `docs/diagnostics/2026-12-23/autofocus_cases.json`, against
//! Chrome for Testing 148.0.7778.216 (`autofocus.mjs`, `autofocus_cft148.json`).

#![cfg(feature = "headless")]

use super::load_turns_tests::{html, serve};
use super::*;

const CASES: &str = include_str!("../../../../docs/diagnostics/2026-12-23/autofocus_cases.json");
const PIN: &str = include_str!("../../../../docs/diagnostics/2026-12-23/autofocus_cft148.json");

/// Where this engine differs for a reason of its own.
const DIFFERS: [&str; 3] = [
    // Going to a fragment does not focus what it names.
    "fragment that names the field",
    "fragment that names another field",
    // A frame's elements are not asked for.
    "in a frame of this site",
];

fn read(engine: &mut Engine, view: EngineViewId, script: &str) -> String {
    let got = engine.execute_script(view, script).expect("script");
    got.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&got).to_string()
}

/// The page's focused element and its value, after the case's own steps.
fn run(case: &serde_json::Value, yielding: bool) -> String {
    let text = |key: &str| case[key].as_str().unwrap_or_default();
    let page = format!("<!DOCTYPE html>{}", text("html").replace("CROSS", "http://localhost:9"));
    let server = serve(vec![("/", html(&page)), ("/frame", html(text("frame"))), ("/slow", ("image/png", Vec::new(), 300))]);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let url = server.url(&format!("/{}", text("hash")));
    // As the app loads a page, and as a capture does.
    match yielding {
        true => drop(rt.block_on(engine.load_url_yielding(view, url)).expect("load")),
        false => rt.block_on(engine.load_url(view, url)).expect("load"),
    }
    let settle = |engine: &mut Engine| (0..12).for_each(|_| drop(rt.block_on(engine.pump_live(view, 20))));
    settle(&mut engine);
    if let Some(at) = case["click"].as_array() {
        let (x, y) = (at[0].as_f64().unwrap() as f32, at[1].as_f64().unwrap() as f32);
        engine.mouse_move_at_point(view, x, y);
        engine.mouse_down_at_point(view, x, y);
        engine.click_at_point(view, x, y);
    }
    if !text("key").is_empty() {
        engine.handle_text_key(view, 0, text("key"), false, false, false);
    }
    if !text("then").is_empty() {
        read(&mut engine, view, text("then"));
        settle(&mut engine);
    }
    read(&mut engine, view, "var e = document.activeElement; (e.id || e.localName) + '|' + (e.value || '')")
}

#[test]
fn autofocus_goes_where_it_does_in_chrome() {
    let cases: Vec<serde_json::Value> = serde_json::from_str(CASES).unwrap();
    let pin: serde_json::Value = serde_json::from_str(PIN).unwrap();
    assert_eq!(pin["browser"], "148.0.7778.216");
    let chrome = pin["focus"].as_object().unwrap();
    assert_eq!(cases.len(), chrome.len());
    let mut wrong = Vec::new();
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        // The recording: element, ring, scrolled, value, caret.
        let theirs: Vec<&str> = chrome[name].as_str().unwrap().split('|').collect();
        let theirs = format!("{}|{}", theirs[0], theirs[3]);
        for yielding in [true, false] {
            let ours = run(case, yielding);
            if (ours == theirs) == DIFFERS.contains(&name) {
                wrong.push(format!("{name} (yielding: {yielding}): {ours}, Chrome {theirs}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Typing after landing goes into the field, and its focus shows as the keyboard's (`:focus-visible`).
#[test]
fn the_field_takes_the_keys_and_the_page_hears_its_focus() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    let page = "<!DOCTYPE html><style>button:focus-visible{color:rgb(1,2,3)}</style><p>x</p>\
        <script>var log=[];['focus','focusin','load'].forEach(t=>addEventListener(t,e=>log.push(t),true))</script>\
        <textarea id=a autofocus></textarea>";
    engine.load_html(view, page).expect("load");
    engine.handle_text_key(view, 0, "w", false, false, false);
    assert_eq!(read(&mut engine, view, "a.value + ' ' + log.filter(t => t !== 'load')"), "w focus,focusin");
    engine.load_html(view, &page.replace("textarea", "button")).expect("load");
    assert_eq!(read(&mut engine, view, "getComputedStyle(a).color"), "rgb(1, 2, 3)", "a new page, asked again");
}
