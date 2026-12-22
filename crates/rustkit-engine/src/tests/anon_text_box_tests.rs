//! ANON-TEXT: the anonymous boxes around text. A run directly in a flex container ignored
//! `text-align`, was one line tall however it wrapped and did not wrap again when the item shrank;
//! one directly in a grid was no item; and the text of generated content repeated its pseudo-element's margins and size.
//!
//! `tools/parity_oracle/anon_text_box_cases.json` holds the pages and what Chrome for Testing
//! 148.0.7778.216 answers to its `expr`: every element with an id, and `[x:y:width]` for each line
//! of its own text (`grid_flexible_row_log.mjs --file anon_text_box_cases.json --write`).

use super::*;

/// Not this change's: an inline-block pseudo-element inside a bold inline seats 3px low, as on
/// develop, so its line is 3px taller. The widths are right.
const KNOWN: &[&str] = &["pm-ib-pseudo"];

#[test]
fn text_in_anonymous_boxes_as_in_chrome() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tools/parity_oracle/anon_text_box_cases.json")).expect("case file");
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
        if (got == chrome) == KNOWN.contains(&name) {
            wrong.push(format!("{name}:\n  rustkit {got}\n  chrome  {chrome}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} wrong\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

/// The numbered badge: a flex pseudo-element centres its text, as the same box made of elements
/// does (generated text has no node, so script cannot measure it).
#[test]
fn a_flex_pseudo_element_centres_its_text() {
    let mut engine = Engine::new(EngineConfig::default()).expect("engine");
    let view = engine.create_headless_view(Bounds::new(0, 0, 800, 600)).expect("headless view");
    let badge = "display:flex;width:24px;height:24px;align-items:center;justify-content:center";
    let html = format!(
        "<!doctype html><style>body{{margin:0;font:16px Arial}}.p::before{{content:'7';{badge}}}.q{{{badge}}}\
         .r{{position:relative}}.r::before{{content:'7';position:absolute;top:60px;left:0;{badge}}}</style><div class=p></div><div class=q>7</div><div class=r></div>"
    );
    engine.load_html(view, &html).expect("load_html");
    fn texts(b: &LayoutBox, out: &mut Vec<(f32, f32)>) {
        if matches!(&b.box_type, BoxType::Text(t) if t == "7") {
            out.push((b.dimensions.content.x, b.dimensions.content.y));
        }
        b.children.iter().for_each(|c| texts(c, out));
    }
    let mut at = Vec::new();
    texts(engine.views.get(&view).expect("view").layout.as_ref().expect("laid out"), &mut at);
    assert_eq!(at.len(), 3, "{at:?}");
    let (element, near) = (at[1], |a: f32, b: f32| (a - b).abs() < 0.1);
    assert!(element.0 > 6.0 && element.1 > 24.0 + 1.0, "the element's own text is centred: {at:?}");
    assert!(near(at[0].0, element.0) && near(at[0].1, element.1 - 24.0), "in flow: {at:?}");
    assert!(near(at[2].0, element.0) && near(at[2].1, element.1 + 84.0), "out of flow: {at:?}");
}
