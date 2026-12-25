//! Property aliases (`-webkit-transform`, `grid-gap`) and the 2009 flexbox (`display: -webkit-box`)
//! against Chrome 148's answers (tools/parity_oracle/css_alias_cases.json, css_cases_log.mjs).

use super::css_cases::check;
use super::*;
use rustkit_layout::DisplayCommand;

const CASES: &str = include_str!("../../../../tools/parity_oracle/css_alias_cases.json");

#[test]
fn an_alias_in_a_stylesheet_sets_the_real_property() {
    check(CASES, "sheet ");
    check(CASES, "keyframes");
}

#[test]
fn an_alias_in_an_inline_style_sets_the_real_property() {
    check(CASES, "inline ");
}

#[test]
fn the_cssom_and_supports_know_an_alias() {
    check(CASES, "rule style");
    check(CASES, "computed reads");
    check(CASES, "supports ");
}

#[test]
fn a_webkit_box_is_laid_out_by_its_own_properties() {
    check(CASES, "box ");
}

/// Text beside a span in a `-webkit-box` is in an anonymous item: visible, in the box's colour.
#[test]
fn text_beside_a_span_in_a_webkit_box_is_painted() {
    let html = "<!doctype html><div style='display:-webkit-box;font:16px/20px Arial;color:rgb(1, 2, 3)'>one <span>two</span></div>";
    let engine = Engine::new(EngineConfig::default()).expect("engine");
    let document = Rc::new(Document::parse_html(html).expect("parse"));
    let mut layout = engine.build_layout_from_document(&document, &[]);
    layout.layout(&Dimensions { content: Rect::new(0.0, 0.0, 800.0, 0.0), ..Default::default() });
    let commands = DisplayList::build(&layout).commands.to_vec();
    let texts: Vec<&str> = commands
        .iter()
        .filter_map(|c| match c {
            DisplayCommand::Text { text, color, .. } if (color.r, color.g, color.b, color.a) == (1, 2, 3, 1.0) => Some(text.trim()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["one", "two"]);
    assert!(!commands.iter().any(|c| matches!(c, DisplayCommand::PushOpacity(_))));
}

/// The inline children of a `-webkit-box` share lines, so the spaces between them stay. The offset
/// of the last letter from the first is what a block gives the same line. Chrome 148: "one two" at
/// 39.14 in both; two spans with only white space between them touch in a `-webkit-box`.
#[test]
fn spaces_between_the_inline_children_of_a_webkit_box_stay() {
    let engine = Engine::new(EngineConfig::default()).expect("engine");
    let offset = |display: &str, body: &str| {
        let html = format!("<!doctype html><div style='display:{display};font:16px/20px Arial'>{body}</div>");
        let document = Rc::new(Document::parse_html(&html).expect("parse"));
        let mut layout = engine.build_layout_from_document(&document, &[]);
        layout.layout(&Dimensions { content: Rect::new(0.0, 0.0, 800.0, 0.0), ..Default::default() });
        // The place of each text's first glyph that is not a space.
        let at: Vec<f32> = DisplayList::build(&layout)
            .commands
            .iter()
            .filter_map(|c| match c {
                DisplayCommand::Text { text, x, advances, .. } if !text.trim().is_empty() => {
                    let spaces = text.chars().take_while(|c| *c == ' ').count();
                    Some(x + advances.iter().flatten().take(spaces).sum::<f32>())
                }
                _ => None,
            })
            .collect();
        assert_eq!(at.len(), 2, "{display}: {body}");
        at[1] - at[0]
    };
    for (body, same_line) in [
        ("one <span>two</span>", "one <span>two</span>"),
        (" one <span>two </span>", "one <span>two</span>"),
        ("<span>a </span> <span>b</span>", "<span>a </span><span>b</span>"),
        ("<span>a</span> <span> b</span>", "<span>a</span><span> b</span>"),
        ("<span>a </span><span> b</span>", "<span>a </span><span>b</span>"),
        ("<span>a</span> <span>b</span>", "<span>a</span><span>b</span>"),
    ] {
        let (got, want) = (offset("-webkit-box", body), offset("block", same_line));
        assert!((got - want).abs() < 0.1, "{body}: {got}, a block {want}");
    }
}
