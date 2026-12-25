//! `list-style`, list markers and counters against Chrome 148's answers
//! (tools/parity_oracle/css_lists_cases.json, css_cases_log.mjs). A page cannot read an outside marker,
//! so where those are painted is pinned here from the ink of Chrome's screenshots.

use super::css_cases::check;
use super::*;
use rustkit_layout::DisplayCommand;

const CASES: &str = include_str!("../../../../tools/parity_oracle/css_lists_cases.json");

#[test]
fn list_and_counter_properties_compute() {
    check(CASES, "style ");
}

#[test]
fn a_marker_takes_the_space_chrome_gives_it() {
    check(CASES, "box ");
}

#[test]
fn counters_count() {
    check(CASES, "number ");
}

#[test]
fn markers_are_numbered_by_their_list() {
    check(CASES, "marker ");
}

/// What a page paints, laid out 800 wide.
fn painted(html: &str) -> Vec<DisplayCommand> {
    let engine = Engine::new(EngineConfig::default()).expect("engine");
    let document = Rc::new(Document::parse_html(html).expect("parse"));
    let mut layout = engine.build_layout_from_document(&document, &[]);
    layout.layout(&Dimensions { content: Rect::new(0.0, 0.0, 800.0, 0.0), ..Default::default() });
    DisplayList::build(&layout).commands.to_vec()
}

fn list(style: &str, items: &str) -> Vec<DisplayCommand> {
    painted(&format!(
        "<!doctype html><style>body{{margin:0}}ul{{margin:0;padding:0 0 0 100px;{style}}}</style><ul>{items}</ul>"
    ))
}

/// Left, top and side of each shape. Chrome's ink for the same page: 84,8 5x5 at 16px, 85,7 4x4 at 13px,
/// 74,17 10x10 at 32px.
#[test]
fn an_outside_shape_hangs_where_chrome_draws_it() {
    for (font, x, y, side) in
        [("16px/20px Arial", 84.0, 8.0, 5.0), ("13px/18px Arial", 85.0, 7.0, 4.0), ("32px/40px Arial", 74.0, 17.0, 10.0)]
    {
        for shape in ["disc", "circle", "square"] {
            let got: Vec<(f32, f32, f32)> = list(&format!("font:{font};list-style:{shape}"), "<li>MMM")
                .iter()
                .filter_map(|c| match c {
                    DisplayCommand::FillCircle { cx, cy, radius, .. } if shape == "disc" => {
                        Some((cx - radius, cy - radius, radius * 2.0))
                    }
                    DisplayCommand::StrokeCircle { cx, cy, radius, .. } if shape == "circle" => {
                        Some((cx - radius, cy - radius, radius * 2.0))
                    }
                    DisplayCommand::SolidColor(_, r) if shape == "square" && r.width < 20.0 => Some((r.x, r.y, r.width)),
                    _ => None,
                })
                .collect();
            assert_eq!(got, [(x, y, side)], "{shape} at {font}");
        }
    }
}

/// Each marker's text ends where its item's content starts, on the first line's baseline.
#[test]
fn outside_numbers_end_at_the_items_content() {
    let runs: Vec<(String, f32, f32)> =
        list("font:16px/20px Arial;list-style:decimal", "<li>MMM<li value=41>MMM<li><p style='margin:0'>MMM")
            .iter()
            .filter_map(|c| match c {
                DisplayCommand::Text { text, x, y, advances, .. } => {
                    let width: f32 = advances.iter().flatten().sum();
                    Some((text.clone(), x + if text == "MMM" { 0.0 } else { width }, *y))
                }
                _ => None,
            })
            .collect();
    let texts: Vec<&str> = runs.iter().map(|r| r.0.as_str()).filter(|t| *t != "MMM").collect();
    assert_eq!(texts, ["1. ", "41. ", "42. "]);
    for (text, x, _) in &runs {
        assert!((x - 100.0).abs() < 0.1, "{text}: {x}");
    }
    let ys = |own: bool| runs.iter().filter(|r| (r.0 == "MMM") == own).map(|r| r.2.round()).collect::<Vec<_>>();
    assert_eq!(ys(true), ys(false));
}

#[test]
fn a_marker_rule_colours_the_marker_alone() {
    let commands = painted(
        "<!doctype html><style>li::marker{color:rgb(1, 2, 3)}</style><ul><li>MMM</ul>",
    );
    let red = |c: &DisplayCommand| matches!(c, DisplayCommand::FillCircle { color, .. } if (color.r, color.g, color.b) == (1, 2, 3));
    assert_eq!(commands.iter().filter(|c| red(c)).count(), 1);
}

/// An inside marker's box is an anonymous one: built from the item, visible, in the item's colour.
#[test]
fn an_inside_marker_is_painted() {
    let own = "font:16px/20px Arial;color:rgb(1, 2, 3)";
    let mine = |color: &rustkit_css::Color| (color.r, color.g, color.b, color.a) == (1, 2, 3, 1.0);
    let faded = |list: &[DisplayCommand]| list.iter().any(|c| matches!(c, DisplayCommand::PushOpacity(_)));
    let disc = list(&format!("{own};list-style:disc inside"), "<li>MMM");
    let discs = disc.iter().filter(|c| matches!(c, DisplayCommand::FillCircle { color, .. } if mine(color)));
    assert_eq!((discs.count(), faded(&disc)), (1, false));
    let number = list(&format!("{own};list-style:decimal inside"), "<li>MMM");
    let texts: Vec<&str> = number
        .iter()
        .filter_map(|c| match c {
            DisplayCommand::Text { text, color, .. } if mine(color) => Some(text.trim()),
            _ => None,
        })
        .collect();
    assert_eq!((texts, faded(&number)), (vec!["1.", "MMM"], false));
}
