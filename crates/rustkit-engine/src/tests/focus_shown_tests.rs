//! `focus()` takes only what the page shows and does not keep from the user, with the styles of the moment.
//!
//! `docs/diagnostics/2026-12-22/focus_shown.html` asks for the focus on each element after a visible button has it;
//! Chrome for Testing 148.0.7778.216's answers are in `focus_shown_cft148.json`.

#![cfg(feature = "headless")]

use super::*;

const PAGE: &str = include_str!("../../../../docs/diagnostics/2026-12-22/focus_shown.html");
const PIN: &str = include_str!("../../../../docs/diagnostics/2026-12-22/focus_shown_cft148.json");

/// Where this engine differs for a reason of its own.
const DIFFERS: [&str; 3] = [
    // `content-visibility: hidden` is not implemented: its contents are painted, and so take the focus.
    "in_cv",
    // Chrome gives a media element with controls the focus even with `display: none`; nothing shows it.
    "none_video",
    // A focused element that stops being rendered keeps the focus.
    "hidden while focused, same turn",
];

#[test]
fn focus_goes_where_it_does_in_chrome() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    engine.load_html(view, PAGE).expect("load");
    let got = engine.execute_script(view, "var got = run(); Object.keys(got).map(k => k + '=' + got[k]).join('|')").unwrap();
    let got = got.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or_else(|| panic!("{got}"));
    let pin: serde_json::Value = serde_json::from_str(PIN).unwrap();
    assert_eq!(pin["browser"], "148.0.7778.216");
    let chrome = pin["focus"].as_object().unwrap();
    assert_eq!(got.split('|').count(), chrome.len());
    let wrong: Vec<_> = got
        .split('|')
        .filter_map(|line| line.split_once('='))
        .filter(|(name, ours)| {
            let theirs = chrome[*name].as_str().unwrap();
            // Which events the windows hear when a frame takes the focus is not judged here.
            let (ours, theirs) = match name.ends_with("frame") {
                true => (ours.split(' ').next(), theirs.split(' ').next()),
                false => (Some(*ours), Some(theirs)),
            };
            !DIFFERS.contains(name) && ours != theirs
        })
        .map(|(name, ours)| format!("{name}: {ours}, Chrome {}", chrome[name]))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}
