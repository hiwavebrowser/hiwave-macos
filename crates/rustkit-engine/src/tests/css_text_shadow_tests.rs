//! `text-shadow` against Chrome 148's computed values (tools/parity_oracle/css_text_shadow_cases.json,
//! css_cases_log.mjs), and the commands it paints.

use super::css_cases::check;
use super::*;
use rustkit_layout::DisplayCommand;

const CASES: &str = include_str!("../../../../tools/parity_oracle/css_text_shadow_cases.json");

#[test]
fn text_shadow_computes() {
    check(CASES, "value ");
    check(CASES, "inherit ");
}

/// `(kind, x offset, y offset, red, blur)` of each text command, from the text itself (the last).
fn painted(style: &str) -> Vec<(&'static str, f32, f32, u8, f32)> {
    let engine = Engine::new(EngineConfig::default()).expect("engine");
    let html = format!("<!doctype html><style>body{{margin:0;font:20px Arial;color:rgb(7, 7, 7);{style}}}</style><div>MMM</div>");
    let document = Rc::new(Document::parse_html(&html).expect("parse"));
    let mut layout = engine.build_layout_from_document(&document, &[]);
    layout.layout(&Dimensions { content: Rect::new(0.0, 0.0, 800.0, 0.0), ..Default::default() });
    let runs: Vec<_> = DisplayList::build(&layout)
        .commands
        .iter()
        .filter_map(|c| match c {
            DisplayCommand::Text { x, y, color, .. } => Some(("text", *x, *y, color.r, 0.0)),
            DisplayCommand::BlurredText { x, y, color, blur, .. } => Some(("blurred", *x, *y, color.r, *blur)),
            _ => None,
        })
        .collect();
    let (_, x0, y0, _, _) = *runs.last().expect("text");
    runs.into_iter().map(|(kind, x, y, red, blur)| (kind, x - x0, y - y0, red, blur)).collect()
}

#[test]
fn shadows_paint_under_the_text_the_first_on_top() {
    assert_eq!(painted("text-shadow: none"), [("text", 0.0, 0.0, 7, 0.0)]);
    assert_eq!(
        painted("text-shadow: 1px 2px rgb(1, 0, 0), -3px 0 4px rgb(2, 0, 0), 5px 5px"),
        [
            ("text", 5.0, 5.0, 7, 0.0),
            ("blurred", -3.0, 0.0, 2, 4.0),
            ("text", 1.0, 2.0, 1, 0.0),
            ("text", 0.0, 0.0, 7, 0.0),
        ]
    );
}
