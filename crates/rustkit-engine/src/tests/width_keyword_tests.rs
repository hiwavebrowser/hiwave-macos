//! WIDTH-KEYWORDS: `min-content`, `max-content` and `fit-content` as `width`, `min-width` and
//! `max-width` (css-sizing-3 §3.2). As a limit `fit-content` was laid out as 0 and the other two
//! were dropped; an out-of-flow box with `width: max-content` was 0 wide.
//!
//! `tools/parity_oracle/width_keyword_cases.json` holds the pages and what Chrome for Testing
//! 148.0.7778.216 reports for every element with an id (`id:x:y:width:height`;
//! `grid_flexible_row_log.mjs --file width_keyword_cases.json --write`).

use super::*;
use crate::incremental_layout::{set_mode_for_test, Mode};

const BOXES: &str = "Array.prototype.map.call(document.querySelectorAll('[id]'), function (e) {\
    var r = e.getBoundingClientRect();\
    return e.id + ':' + Math.round(r.left) + ':' + Math.round(r.top) + ':' + Math.round(r.width) + ':' + Math.round(r.height);\
    }).join(' ')";

/// Cases that differ from Chrome for a reason other than the keyword, each with that reason.
const KNOWN: &[(&str, &str)] = &[
    ("width-max-content-table", "inline boxes directly in a table are measured as if stacked"),
    ("min-width-max-content-table", "inline boxes directly in a table are measured as if stacked"),
    ("max-width-max-content-table", "inline boxes directly in a table are measured as if stacked"),
    ("width-fit-content-table", "inline boxes directly in a table are measured as if stacked"),
    ("min-width-fit-content-table", "inline boxes directly in a table are measured as if stacked"),
    ("max-width-fit-content-table", "inline boxes directly in a table are measured as if stacked"),
];

#[test]
fn content_keyword_widths_as_in_chrome() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/width_keyword_cases.json")).expect("case file");
    let (w, h) = (data["viewport"][0].as_u64().unwrap(), data["viewport"][1].as_u64().unwrap());
    let cases = data["cases"].as_array().expect("cases");
    let mut wrong = Vec::new();
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let chrome = case["chrome_boxes"].as_str().expect("run grid_flexible_row_log.mjs --write");
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let id = engine.create_headless_view(Bounds::new(0, 0, w as u32, h as u32)).expect("headless view");
        engine.load_html(id, case["html"].as_str().unwrap()).expect("load_html");
        let got = engine.execute_script(id, BOXES).expect("script");
        let got = got.strip_prefix("String(\"").and_then(|v| v.strip_suffix("\")")).unwrap_or(&got);
        let known = KNOWN.iter().any(|(n, _)| *n == name);
        if (got == chrome) == known {
            wrong.push(format!("{name}{}:\n  rustkit {got}\n  chrome  {chrome}", if known { " (known, now right)" } else { "" }));
        }
    }
    assert!(wrong.is_empty(), "{} of {} wrong\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

/// A box whose width follows its content through a keyword cannot stand while a block inside it
/// is laid out alone: incremental layout moves its root up past it. Verify mode compares every
/// rect with a full layout and panics on a difference.
#[test]
fn a_keyword_width_follows_a_text_change_inside_it() {
    for css in ["width:max-content", "width:min-content", "width:fit-content", "width:10px;min-width:max-content", "max-width:max-content"] {
        set_mode_for_test(Some(Mode::Verify));
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds { x: 0, y: 0, width: 400, height: 300 }).expect("view");
        let html = format!("<div><div style='padding:1px'><div id=k style='{css}'><div><p id=t>b</p></div></div></div><p>after</p></div>");
        engine.load_html(view, &html).expect("load_html");
        let width = |engine: &mut Engine| -> f32 {
            let got = engine.execute_script(view, "'' + document.getElementById('k').getBoundingClientRect().width").expect("script");
            got.trim_start_matches("String(\"").trim_end_matches("\")").parse().expect("a number")
        };
        let before = width(&mut engine);
        engine.execute_script(view, "document.getElementById('t').firstChild.data = 'unbreakable-text'.repeat(3)").expect("script");
        let after = width(&mut engine);
        set_mode_for_test(None);
        assert!(after > before + 50.0, "{css}: {before} then {after}");
    }
}
