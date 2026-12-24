//! `env()` (CSS Environment Variables 1): the safe-area insets are 0 in a desktop window, an unknown name takes
//! its fallback, and with none the declaration is invalid at computed-value time, as for `var()`.
//!
//! Every declaration with an `env()` was dropped: x.com's "Scan to get the app" card lost its `inset-inline-end`
//! and `bottom` and sat over the headline at the top left.
//!
//! `tools/parity_oracle/css_env_cases.json` holds the pages and what Chrome for Testing 148.0.7778.216 computes
//! for each (`css_env_log.mjs --write`).

use super::*;

/// `env()` with no name is a parse error in Chrome, so the declaration before it wins. Here, as for `var()`, it is only
/// invalid at computed-value time. A page listed here that starts to match fails the test.
const GAPS: &[&str] = &["no-name"];

#[test]
fn env_computes_what_chrome_computes() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/css_env_cases.json")).expect("case file");
    let (w, h) = (data["viewport"][0].as_u64().unwrap() as u32, data["viewport"][1].as_u64().unwrap() as u32);
    let text = |case: &serde_json::Value, key: &str| case[key].as_str().unwrap_or("").to_string();
    let mut differ = Vec::new();
    for case in data["cases"].as_array().expect("cases") {
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let id = engine.create_headless_view(Bounds::new(0, 0, w, h)).expect("headless view");
        let html = format!(
            "<!doctype html>{}<style>body{{margin:0}}#t{{padding-top:9px}}{}</style><div id=\"t\" style=\"{}\"></div>",
            text(case, "head"),
            text(case, "css"),
            text(case, "inline")
        );
        engine.load_html(id, &html).expect("load_html");
        let read = match text(case, "read").as_str() {
            "rect" => "(function () { var r = document.getElementById('t').getBoundingClientRect(); return [r.x, r.y, r.width, r.height].join(','); })()".to_string(),
            property => format!("getComputedStyle(document.getElementById('t')).getPropertyValue('{property}')"),
        };
        let raw = engine.execute_script(id, &read).expect("script");
        let got = raw.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&raw).replace("\\\"", "\"");
        let want = case["expect"].as_str().expect("run css_env_log.mjs --write");
        if (got == want) == GAPS.contains(&text(case, "name").as_str()) {
            differ.push(format!("{}: {} {}\n    got  {got}\n    want {want}", text(case, "name"), text(case, "css"), text(case, "read")));
        }
    }
    assert!(differ.is_empty(), "{} pages differ from Chrome 148:\n{}", differ.len(), differ.join("\n"));
}
