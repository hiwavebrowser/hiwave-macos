//! The vertical padding and borders of an inline box reach out of its line and move nothing (CSS 2.1 §10.6.1, §10.8).
//!
//! `tools/parity_oracle/inline_edges_page.html` has the shapes and writes one line for each; `inline_edges_chrome.txt` has
//! the lines of Chrome for Testing 148.0.7778.216 (`inline_edges_log.mjs --write`).

#[cfg(target_os = "macos")]
use super::*;

#[cfg(target_os = "macos")]
const PAGE: &str = include_str!("../../../../tools/parity_oracle/inline_edges_page.html");
#[cfg(target_os = "macos")]
const CHROME: &str = include_str!("../../../../tools/parity_oracle/inline_edges_chrome.txt");

/// Shapes that differ from Chrome for another reason than the edges. One that starts to match fails the test.
#[cfg(target_os = "macos")]
const GAPS: &[&str] = &[
    "space",                     // a space is 0.1 px narrower than Chrome's
    "super", "middle", "raised", // `vertical-align` does not move an inline box, so its line is not taller
    "wraps", "wrapsmid", "breaks", // an inline over several lines has one rect, as wide as the widest line with its edges
];

/// On macOS, where the recorded font is: the page has the places of texts.
#[test]
#[cfg(target_os = "macos")]
fn an_inlines_vertical_edges_reach_out_of_its_line_as_in_chrome() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("view");
    engine.load_html(view, PAGE).expect("load_html");
    let (mut wrong, mut closed) = (Vec::new(), Vec::new());
    for (i, want) in CHROME.lines().filter(|l| !l.starts_with('#')).enumerate() {
        let line = format!("document.getElementById('o').textContent.split('\\n')[{i}]");
        let got = engine.execute_script(view, &line).expect("script");
        let got = got.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&got);
        let name = want.split(':').next().unwrap_or_default();
        match (got == want, GAPS.contains(&name)) {
            (false, false) => wrong.push(format!("chrome {want}\n  ours {got}")),
            (true, true) => closed.push(name),
            _ => {}
        }
    }
    assert!(wrong.is_empty(), "{} lines differ:\n{}", wrong.len(), wrong.join("\n"));
    assert!(closed.is_empty(), "these are as in Chrome now, take them off the list: {closed:?}");
}
