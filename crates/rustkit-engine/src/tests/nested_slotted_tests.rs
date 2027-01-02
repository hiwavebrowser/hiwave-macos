//! A node assigned to a slot that is assigned to another slot is among the nodes of both (CSS Scoping 1 §3.2: assigned
//! after flattening), so the `::slotted()` rules of both trees match it. Of two trees the outer one's normal declarations
//! win and the inner one's `!important` ones (CSS Cascade 4 §6.1).
//!
//! `tools/parity_oracle/nested_slotted_page.html` has the shapes and writes one line for each; `nested_slotted_chrome.txt`
//! has the lines of Chrome for Testing 148.0.7778.216 (`nested_slotted_log.mjs --write`).

use super::*;

const PAGE: &str = include_str!("../../../../tools/parity_oracle/nested_slotted_page.html");
const CHROME: &str = include_str!("../../../../tools/parity_oracle/nested_slotted_chrome.txt");

#[test]
fn the_slotted_rules_of_every_tree_a_node_is_slotted_into_apply() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("view");
    engine.load_html(view, PAGE).expect("load_html");
    let mut wrong = Vec::new();
    for (i, want) in CHROME.lines().filter(|l| !l.starts_with('#')).enumerate() {
        let line = format!("document.getElementById('o').textContent.split('\\n')[{i}]");
        let got = engine.execute_script(view, &line).expect("script");
        let got = got.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&got);
        if got != want {
            wrong.push(format!("chrome {want}\n  ours {got}"));
        }
    }
    assert!(wrong.is_empty(), "{} lines differ:\n{}", wrong.len(), wrong.join("\n"));
}
