//! The min-content width a box asks of its parent (css-sizing-3 §5.2): text that does not wrap is as wide as its widest
//! line, a `<br>` ends one, and a child counts between its own `min-width` and `max-width`.
//!
//! `tools/parity_oracle/min_content_bounds_cases.json` holds the pages, each with a box that is as narrow as its content
//! lets it, and the boxes Chrome for Testing 148.0.7778.216 reports for every element with an id
//! (`grid_flexible_row_log.mjs --file min_content_bounds_cases.json --write`).

#[cfg(target_os = "macos")]
use super::*;

/// The expression `grid_flexible_row_log.mjs` evaluates in Chromium
/// (`BOXES_XYWH`).
#[cfg(target_os = "macos")]
const BOXES: &str = "Array.prototype.map.call(document.querySelectorAll('[id]'), function (e) {\
    var r = e.getBoundingClientRect();\
    return e.id + ':' + Math.round(r.left) + ':' + Math.round(r.top) + ':' + Math.round(r.width) + ':' + Math.round(r.height);\
    }).join(' ')";

/// Shapes that do not match Chrome yet, each with its reason. A shape listed
/// here that starts to match fails the test, so the list cannot go stale.
#[cfg(target_os = "macos")]
const GAPS: &[&str] = &[
    // The widths are right. An inline-block made for a pseudo-element stands on the line's bottom, not on its text's
    // baseline: the line is 4 px taller.
    "pseudo-inline-block-min",
    "pseudo-inline-block-min-nowrap",
    "pseudo-inline-block-max",
    "pseudo-only",
    // The width is right. An inline-block around a table stands on the table's text, in Chrome on its bottom.
    "table-max-in-inline-block",
    // The bounds do not count, as in Chrome. A word that goes on from one inline box to the next is measured as two.
    "pseudo-inline-min",
    "pseudo-inline-max",
];

/// On macOS, where the recorded font is: the widths are those of texts.
#[test]
#[cfg(target_os = "macos")]
fn a_childs_breaks_and_bounds_count_in_the_min_content_width() {
    let data: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../tools/parity_oracle/min_content_bounds_cases.json"
    ))
    .expect("case file");
    let (w, h) = (
        data["viewport"][0].as_u64().unwrap(),
        data["viewport"][1].as_u64().unwrap(),
    );
    let mut wrong = Vec::new();
    let mut gaps_that_pass = Vec::new();
    for case in data["cases"].as_array().expect("cases") {
        let name = case["name"].as_str().unwrap();
        let chrome = case["chrome_boxes"]
            .as_str()
            .expect("pinned chrome boxes");

        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let id = engine
            .create_headless_view(Bounds::new(0, 0, w as u32, h as u32))
            .expect("headless view");
        engine
            .load_html(id, case["html"].as_str().unwrap())
            .expect("load_html");
        let value = engine.execute_script(id, BOXES).expect("script");
        let got = value
            .strip_prefix("String(\"")
            .and_then(|v| v.strip_suffix("\")"))
            .unwrap_or(&value);

        match (got == chrome, GAPS.contains(&name)) {
            (false, false) => wrong.push(format!("{name}\n   engine {got}\n   chrome {chrome}")),
            (true, true) => gaps_that_pass.push(name),
            _ => {}
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert!(
        gaps_that_pass.is_empty(),
        "listed as a gap but matches Chrome now, take it off the list: {gaps_that_pass:?}"
    );
}
