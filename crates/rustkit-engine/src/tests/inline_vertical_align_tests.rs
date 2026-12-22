//! INLINE-VALIGN: `sub`, `sup` and `vertical-align` on inline text and atomic inlines (CSS 2.1
//! §10.8.1). They were parsed, except lengths and percentages, and laid out as `baseline`.
//!
//! `tools/parity_oracle/inline_vertical_align_cases.json` holds the pages and what Chrome for
//! Testing 148.0.7778.216 answers to its `expr`: the top (and height) of the line's block, of what
//! follows it and of empty boxes, and `[top]` of each line of every element's own text
//! (`grid_flexible_row_log.mjs --file inline_vertical_align_cases.json --write`).

use super::*;

fn numbers(s: &str) -> (String, Vec<f32>) {
    let mut shape = String::new();
    let mut out = Vec::new();
    for part in s.split_inclusive(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')) {
        let digits = part.trim_end_matches(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'));
        if let Ok(n) = digits.parse() {
            out.push(n);
            shape.push('#');
        }
        shape.push_str(&part[digits.len()..]);
    }
    (shape, out)
}

#[test]
fn inline_boxes_sit_where_chrome_puts_them() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/inline_vertical_align_cases.json")).expect("case file");
    let expr = data["expr"].as_str().expect("expr");
    let cases = data["cases"].as_array().expect("cases");
    let mut wrong = Vec::new();
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let chrome = case["chrome_boxes"].as_str().expect("run grid_flexible_row_log.mjs --write");
        let mut engine = Engine::new(EngineConfig::default()).expect("engine");
        let view = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
        engine.load_html(view, case["html"].as_str().unwrap()).expect("load_html");
        let got = engine.execute_script(view, expr).expect("script");
        let got = got.trim_start_matches("String(\"").trim_end_matches("\")");
        let ((shape, ours), (want_shape, want)) = (numbers(got), numbers(chrome));
        // Within a pixel: ours seats text on whole pixels, Chrome's rects carry the fraction.
        if shape != want_shape || ours.iter().zip(&want).any(|(a, b)| (a - b).abs() > 1.0) {
            wrong.push(format!("{name}:\n  rustkit {got}\n  chrome  {chrome}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} wrong\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}
