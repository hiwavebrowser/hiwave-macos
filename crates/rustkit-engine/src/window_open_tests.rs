//! WINDOW-OPEN: `window.open`, `<a target>` and `<form target>` against Chrome for
//! Testing 148.0.7778.216 with its popup blocker on and a person's clicks
//! (`tools/parity_oracle/window_open_cases.mjs`, cases and answers in
//! `tools/parity_oracle/window_open_cases.json`). Runs in the headless engine suite
//! (`cargo test -p rustkit-engine --lib --features headless window_open`).
//!
//! - `window.open` was not defined. With a user activation it asks the embedder for a
//!   tab ([`Engine::take_open_requests`]) and spends the activation (one tab per
//!   click); without one it returns null. `noopener`/`noreferrer` give no opener and a
//!   null return. `_self` navigates the page.
//! - A link with another target was loaded in the page itself (a person's click) or not
//!   followed at all (script's `click()`); a form with one was submitted in the page.
//!   Both open a tab now, with the same activation rule.

use super::*;

/// The case pages and Chrome's answers.
const CASES: &str = include_str!("../../../tools/parity_oracle/window_open_cases.json");

/// What a script evaluates to in the view, as a string.
fn eval(engine: &Engine, id: EngineViewId, script: &str) -> String {
    match engine.views[&id].bindings.as_ref().expect("bindings").evaluate(script) {
        Ok(rustkit_js::JsValue::String(s)) => s,
        Ok(other) => format!("{other:?}"),
        Err(e) => format!("threw: {e}"),
    }
}

/// The path and query of an absolute URL; an `about:` URL whole.
fn short(url: &str) -> String {
    let url = Url::parse(url).expect("an absolute URL");
    if url.scheme() == "about" {
        return url.to_string();
    }
    match url.query() {
        Some(q) => format!("{}?{}", url.path(), q),
        None => url.path().to_string(),
    }
}

/// Load the case as the document at `doc_url`, run its script, click what `act` names
/// as a person would (mouse down, then up and click), let 200 ms of the page's timers run, and answer as the probe does:
/// `tabs=... ret=... page=...`.
fn run(html: &str, doc_url: &str, act: &str) -> String {
    let open = "<script>onload=function(){";
    let (page, script) = match html.find(open) {
        Some(at) => {
            let end = html[at..].find("}</script>").expect("the script's end") + at;
            (
                format!("{}{}", &html[..at], &html[end + "}</script>".len()..]),
                Some(html[at + open.len()..end].to_string()),
            )
        }
        None => (html.to_string(), None),
    };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
        .expect("view");
    engine.load_html(id, &page).expect("load_html");
    let doc = Url::parse(doc_url).unwrap();
    let view = engine.views.get_mut(&id).expect("view");
    view.url = Some(doc.clone());
    let bindings = view.bindings.as_ref().expect("bindings");
    bindings.set_location(&doc).unwrap();
    let _ = bindings.take_navigation_requests_with_replace();
    // A script that throws (`window.open` undefined) is an answer, not a harness failure.
    let threw = script.as_ref().and_then(|script| bindings.evaluate_named(script, "https://site.test/app.js").err());
    let mut navigated = None;
    if let Some(target) = act.strip_prefix("click:") {
        let rect = eval(
            &engine,
            id,
            &format!("var r = document.getElementById('{target}').getBoundingClientRect(); (r.left + r.width / 2) + ',' + (r.top + r.height / 2)"),
        );
        let (x, y) = rect.split_once(',').expect("a rect");
        // A person's click is the whole sequence: pointerdown/mousedown, then
        // pointerup/mouseup and click (R1 on #1850: only the down grants activation).
        let (x, y): (f32, f32) = (x.parse().unwrap(), y.parse().unwrap());
        engine.mouse_down_at_point(id, x, y);
        navigated = engine.click_at_point(id, x, y).navigate;
    }
    rt.block_on(engine.pump_live(id, 200));
    let navigated = navigated.or_else(|| engine.take_script_navigation_detail(id).map(|nav| nav.url));
    let tabs: Vec<String> = engine
        .take_open_requests(id)
        .into_iter()
        .map(|r| format!("{}{}", short(&r.url), if r.opener { "+opener" } else { "" }))
        .collect();
    let tabs = if tabs.is_empty() { "none".to_string() } else { tabs.join(",") };
    match navigated {
        Some(url) => format!("tabs={tabs} ret=gone page={}", short(&url)),
        None => {
            let ret = eval(&engine, id, "String(window.__ret)");
            let ret = if threw.is_some() && ret == "undefined" { "threw".to_string() } else { ret };
            format!("tabs={tabs} ret={ret} page=stayed")
        }
    }
}

#[test]
fn window_open_and_targets_go_where_chrome_goes() {
    let cases: serde_json::Value = serde_json::from_str(CASES).expect("cases");
    let mut wrong = Vec::new();
    for (i, case) in cases["cases"].as_array().expect("cases").iter().enumerate() {
        let name = case["name"].as_str().unwrap();
        let chrome = case["chrome"].as_str().unwrap();
        let ours = run(
            case["html"].as_str().unwrap(),
            &format!("http://127.0.0.1:8000/case/{i}"),
            case["act"].as_str().unwrap(),
        );
        if ours != chrome {
            wrong.push(format!("{name}: {ours} (Chrome {chrome})"));
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// A refused popup is logged, not opened; the take after it is empty.
#[test]
fn a_blocked_popup_is_not_queued() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let id = engine
        .create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 })
        .expect("view");
    engine.load_html(id, "<!doctype html><p>x</p>").expect("load_html");
    let ret = eval(&engine, id, "String(window.open('https://site.test/x'))");
    assert_eq!(ret, "null");
    assert!(engine.take_open_requests(id).is_empty());
}

