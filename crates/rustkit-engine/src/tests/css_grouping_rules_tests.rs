//! Rules that hold rules (`@media`, `@supports`, `@container`, `@layer`, `@scope`, `@starting-style`) in the CSSOM:
//! their classes, texts, `cssRules`, `insertRule`, `deleteRule`, media lists, and that an edit reaches the cascade.
//!
//! `tools/parity_oracle/css_grouping_rules_page.html` asks the questions and writes one line for each;
//! `css_grouping_rules_chrome.txt` has the lines of Chrome for Testing 148.0.7778.216 (`css_grouping_rules_log.mjs`).

use super::*;

const PAGE: &str = include_str!("../../../../tools/parity_oracle/css_grouping_rules_page.html");
const CHROME: &str = include_str!("../../../../tools/parity_oracle/css_grouping_rules_chrome.txt");

#[test]
fn rules_that_hold_rules_read_and_edit_as_in_chrome() {
    let server = crate::script_net_tests::serve_routes(vec![("/", "text/html", PAGE.to_string())]);
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 800, height: 600 }).expect("view");
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(engine.load_url(view, url)).expect("load_url");
    let lines = "JSON.stringify(document.getElementById('o').textContent.split('\\n').length)";
    let count: usize = text(&engine.execute_script(view, lines).expect("script")).parse().expect("a number of lines");
    let want: Vec<&str> = CHROME.lines().filter(|l| !l.starts_with('#')).collect();
    assert_eq!(count, want.len(), "the page stopped early or asks more than was recorded");
    let mut bad = Vec::new();
    for (i, want) in want.iter().enumerate() {
        let line = format!("encodeURIComponent(document.getElementById('o').textContent.split('\\n')[{i}])");
        let got = text(&engine.execute_script(view, &line).expect("script"));
        let got = percent_decoded(&got);
        if got != **want {
            bad.push(format!("chrome {want}\n  ours {got}"));
        }
    }
    assert!(bad.is_empty(), "{} of {} lines differ:\n{}", bad.len(), want.len(), bad.join("\n"));
}

/// The value of a string result, which `execute_script` gives in its debug form.
fn text(got: &str) -> String {
    got.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(got).to_string()
}

fn percent_decoded(s: &str) -> String {
    let (bytes, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
    while i < bytes.len() {
        if bytes[i] == b'%' {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).expect("two hex digits"));
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).expect("UTF-8")
}
