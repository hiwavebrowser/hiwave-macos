//! `background-clip: text`: a box's background shows through the glyphs of
//! the text inside it that do not cover it. It showed only for a direct text
//! child with `-webkit-text-fill-color: transparent`: `color: transparent`,
//! which most sites write, left the headline blank, and so did a `<span>` in
//! it. The gradient spans the box, not each line's text.

use super::*;
use rustkit_layout::{Dimensions, DisplayCommand, DisplayList, Rect};

fn commands(css: &str, body: &str) -> Vec<DisplayCommand> {
    let engine = Engine::new(EngineConfig::default()).expect("engine");
    let html = format!("<!doctype html><style>body{{margin:0}}{css}</style><body>{body}</body>");
    let document = Document::parse_html(&html).expect("parse");
    let mut root = engine.build_layout_from_document(&document, &[]);
    root.layout(&Dimensions { content: Rect::new(0.0, 0.0, 800.0, 600.0), ..Default::default() });
    DisplayList::build(&root).commands.iter().cloned().collect()
}

/// `(text, x and width of its gradient)` of every gradient run.
fn gradient_runs(commands: &[DisplayCommand]) -> Vec<(String, f32, f32)> {
    commands
        .iter()
        .filter_map(|c| match c {
            DisplayCommand::GradientText { text, rect, .. } => Some((text.trim().to_string(), rect.x, rect.width)),
            _ => None,
        })
        .collect()
}

/// `(text, colour)` of every plain run.
fn plain_runs(commands: &[DisplayCommand]) -> Vec<(String, rustkit_css::Color)> {
    commands
        .iter()
        .filter_map(|c| match c {
            DisplayCommand::Text { text, color, .. } => Some((text.trim().to_string(), *color)),
            _ => None,
        })
        .collect()
}

const GRADIENT: &str = "background:linear-gradient(90deg,red,blue);-webkit-background-clip:text;";

#[test]
fn a_transparent_color_lets_the_gradient_through_like_a_transparent_fill() {
    for fill in ["color:transparent", "-webkit-text-fill-color:transparent", "color:rgb(9 9 9 / 0)"] {
        let c = commands(&format!("h1{{{GRADIENT}{fill};width:400px}}"), "<h1>Headline</h1>");
        assert_eq!(gradient_runs(&c), [("Headline".to_string(), 0.0, 400.0)], "{fill}");
        assert!(plain_runs(&c).is_empty(), "{fill}");
    }
}

#[test]
fn text_in_a_nested_inline_shows_the_same_gradient() {
    let c = commands(
        &format!("h1{{{GRADIENT}color:transparent;width:400px}}"),
        "<h1>Big <b><i>bold</i></b> one</h1><p>after</p>",
    );
    let runs = gradient_runs(&c);
    assert_eq!(runs.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["Big", "bold", "one"]);
    assert!(runs.iter().all(|r| (r.1, r.2) == (0.0, 400.0)), "{runs:?}");
    // The scope ends with the box.
    assert_eq!(plain_runs(&c), [("after".to_string(), rustkit_css::Color::BLACK)]);
}

#[test]
fn a_plain_background_color_colours_the_text() {
    let c = commands("h1{background:#f80;background-clip:text;color:transparent}", "<h1>x</h1>");
    assert_eq!(plain_runs(&c), [("x".to_string(), rustkit_css::Color::from_rgb(255, 136, 0))]);
}

#[test]
fn an_opaque_color_covers_the_background() {
    let c = commands(&format!("h1{{{GRADIENT}color:#123456}}"), "<h1>x</h1>");
    assert!(gradient_runs(&c).is_empty());
    assert_eq!(plain_runs(&c), [("x".to_string(), rustkit_css::Color::from_rgb(0x12, 0x34, 0x56))]);
}

#[test]
fn the_text_fill_color_paints_the_glyphs_and_is_inherited() {
    let c = commands("p{color:red;-webkit-text-fill-color:#0c0}", "<p>a<b>b</b></p>");
    let green = rustkit_css::Color::from_rgb(0, 0xcc, 0);
    assert_eq!(plain_runs(&c), [("a".to_string(), green), ("b".to_string(), green)]);
}
