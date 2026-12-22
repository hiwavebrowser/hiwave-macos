//! `slotchange` (DOM §4.2.2.5). It never fired, so a component that shows a slot's part of itself once the slot has something
//! stayed empty: microsoft.com's headings, cards and hero.
//!
//! `tools/parity_oracle/slotchange_cases.json` holds the cases and what Chrome for Testing 148.0.7778.216 answers
//! (`slotchange_log.mjs --write`).

use super::*;

/// Cases that differ and why. One that starts to match fails the test.
const GAPS: &[(&str, &str)] = &[
    ("declarative", "there is no Element.setHTMLUnsafe()"),
    (
        "an observer made after",
        "the microtask is queued at the first write once there is a shadow root, not at the first slot that changed, so when a \
         slot did change, its event and the observers' records can come before a promise made in between",
    ),
];

#[test]
fn slotchange_fires_as_in_chrome() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/slotchange_cases.json")).expect("case file");
    let prelude = data["prelude"].as_str().unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let mut differ = Vec::new();
    for case in data["cases"].as_array().expect("cases") {
        let (name, js) = (case["name"].as_str().unwrap(), case["js"].as_str().unwrap_or(""));
        let page = case["page"].as_str();
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let id = engine.create_headless_view(Bounds::new(0, 0, 400, 300)).expect("headless view");
        engine.load_html(id, page.unwrap_or("<!doctype html><body></body>")).expect("load_html");
        let start = format!(
            "window.out = 'pending'; (async function () {{ {prelude}; {js} }})().then(function (v) {{ window.out = String(v); }}, function (e) {{ window.out = 'threw ' + e; }}); 0"
        );
        if page.is_none() {
            engine.execute_script(id, &start).expect("script");
        }
        let mut got = String::new();
        // A page has no promise that says when it is done: ten turns.
        for turn in 0..40 {
            rt.block_on(engine.pump_live(id, 5));
            let raw = engine.execute_script(id, "window.out").expect("script");
            got = raw.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&raw).to_string();
            if (page.is_none() && got != "pending") || (page.is_some() && turn == 10) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let want = case["expect"].as_str().expect("run slotchange_log.mjs --write");
        if (got == want) == GAPS.iter().any(|(gap, _)| *gap == name) {
            differ.push(format!("{name}: {js}\n    got  {got:?}\n    want {want:?}"));
        }
    }
    assert!(differ.is_empty(), "{} cases differ from Chrome 148:\n{}", differ.len(), differ.join("\n"));
}
