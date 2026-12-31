//! The names of a page's global object are among those Chrome 148 has there (tools/parity_oracle/global_names.json,
//! recorded in a page of a local server), and `window` listens as Chrome's does: through `EventTarget.prototype`
//! (window_listeners.json: the page, and what it finds in Chrome).

use super::animation_test_support::{load, pump, read, rt};
use super::*;
use std::collections::BTreeSet;

#[test]
fn a_page_has_no_global_name_that_chrome_lacks() {
    let recorded: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/global_names.json")).expect("json");
    let chrome: BTreeSet<&str> = recorded["names"].as_array().expect("names").iter().filter_map(|n| n.as_str()).collect();
    let (mut engine, view, _server) = load("<!doctype html><body></body>");
    let ours = engine.execute_script(view, "Object.getOwnPropertyNames(window).join(' ')").expect("runs");
    let ours: BTreeSet<&str> = ours.trim_start_matches("String(\"").trim_end_matches("\")").split(' ').collect();
    assert!(ours.len() > 300, "{} names", ours.len());
    println!("Chrome alone: {:?}", chrome.difference(&ours).collect::<Vec<_>>());
    let alone: Vec<_> = ours.difference(&chrome).collect();
    assert!(alone.is_empty(), "{alone:?}");
}

#[test]
fn window_listens_as_chromes_does() {
    answers_are_chromes(include_str!("../../../../tools/parity_oracle/window_listeners.json"));
}

/// The `on…` attributes of the window, the document and elements, `window.event`, and what `DOMContentLoaded` and
/// `load` are at the window.
#[test]
fn event_handlers_are_chromes() {
    answers_are_chromes(include_str!("../../../../tools/parity_oracle/event_handlers.json"));
}

/// A recorded page's lines (`done`), each as Chrome answered it.
fn answers_are_chromes(recorded: &str) {
    let recorded: serde_json::Value = serde_json::from_str(recorded).expect("json");
    let page = recorded["page"].as_str().expect("a page").to_string();
    let server = crate::script_net_tests::serve_routes(vec![("/", "text/html", page)]);
    let mut engine = Engine::new(EngineConfig { nested_contexts: true, post_load_requests_live: true, ..EngineConfig::default() }).expect("engine");
    let view = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).expect("address");
    rt().block_on(engine.load_url(view, url)).expect("load_url");
    for _ in 0..100 {
        if read(&mut engine, view, "typeof done") == "string" {
            break;
        }
        pump(&mut engine, view, 32, 16);
    }
    let ours = read(&mut engine, view, "typeof done === 'string' ? done : 'not done: ' + out.join(' / ')");
    let mut ours = ours.split("\\n");
    let wrong: Vec<String> = recorded["answers"].as_array().expect("answers").iter().filter_map(|chrome| {
        let (ours, chrome) = (ours.next().unwrap_or("nothing"), chrome.as_str().expect("text"));
        (ours != chrome).then(|| format!("{ours}\n    Chrome: {chrome}"))
    }).collect();
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}
