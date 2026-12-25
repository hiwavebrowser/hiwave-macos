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
fn quotes_open_and_close() {
    check(CASES, "quotes ");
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

/// The outside markers a list paints (its left padding is 100px): the left and right edge and the bottom
/// of each. A text's bottom is its command's `y`.
fn outside_markers(kind: &str, css: &str, items: &str) -> Vec<(f32, f32, f32)> {
    painted(&format!(
        "<!doctype html><style>body{{margin:0;font:16px/20px Arial}}p{{margin:0}}ul{{margin:0;padding:0 0 0 100px;{kind}}}{css}</style>\
         <ul>{items}</ul>"
    ))
    .iter()
    .filter_map(|c| match c {
        DisplayCommand::FillCircle { cx, cy, radius, .. } => Some((cx - radius, cx + radius, cy + radius)),
        DisplayCommand::BackgroundImage { rect, position, .. } if *position == (1.0, 1.0) => {
            Some((rect.right() - 10.0, rect.right(), rect.bottom()))
        }
        DisplayCommand::BackgroundImage { rect, position, .. } if *position == (0.0, 1.0) => {
            Some((rect.x, rect.x + 10.0, rect.bottom()))
        }
        DisplayCommand::Text { text, x, y, advances, .. } if text.contains('.') => {
            Some((*x, x + advances.iter().flatten().sum::<f32>(), *y))
        }
        DisplayCommand::FillPolygon { points, .. } => Some((
            points.iter().map(|p| p.0).fold(f32::MAX, f32::min),
            points.iter().map(|p| p.0).fold(f32::MIN, f32::max),
            points.iter().map(|p| p.1).fold(f32::MIN, f32::max),
        )),
        _ => None,
    })
    .collect()
}

const KINDS: [&str; 4] =
    ["list-style:disc", "list-style:decimal", "list-style-image:url(ten.png)", "list-style:disclosure-closed"];

/// An outside marker hangs off the item's border box, on its first line. How far right and down each case
/// moves it from a plain item's, in Chrome 148's ink; the same for every kind of marker.
#[test]
fn an_outside_marker_hangs_off_the_items_box() {
    const FLOAT: &str = "<div style='float:left;width:150px;height:15px;margin-left:-100px'></div>";
    let float = |items: &str| format!("{FLOAT}{items}");
    let cases = [
        ("left padding", "li{padding-left:12px}", "<li>MMM".to_string(), 0.0, 0.0),
        ("padding", "li{padding:8px 12px}", "<li>MMM".to_string(), 0.0, 8.0),
        ("left border", "li{border-left:7px solid}", "<li>MMM".to_string(), 0.0, 0.0),
        ("border and padding", "li{padding-left:12px;border-left:7px solid}", "<li>MMM".to_string(), 0.0, 0.0),
        ("left margin", "li{margin-left:30px}", "<li>MMM".to_string(), 30.0, 0.0),
        ("text-indent", "li{text-indent:25px}", "<li>MMM".to_string(), 0.0, 0.0),
        ("centred", "li{text-align:center;width:200px}", "<li>MMM".to_string(), 0.0, 0.0),
        ("right-aligned", "li{text-align:right;width:200px}", "<li>MMM".to_string(), 0.0, 0.0),
        ("block with padding", "", "<li><p style='padding-left:20px'>MMM</p>".to_string(), 0.0, 0.0),
        ("block with margin", "", "<li><p style='margin-left:20px'>MMM</p>".to_string(), 0.0, 0.0),
        ("both paddings", "li{padding-left:12px}", "<li><p style='padding-left:20px'>MMM</p>".to_string(), 0.0, 0.0),
        ("span with padding", "", "<li><span style='padding-left:20px'>MMM</span>".to_string(), 0.0, 0.0),
        ("empty", "", "<li>".to_string(), 0.0, 0.0),
        ("empty with padding", "li{padding:8px 12px}", "<li>".to_string(), 0.0, 8.0),
        // Only a float from outside the item moves its marker, by as much as it takes of the item's content.
        ("float before", "", float("<li>MMM"), 50.0, 0.0),
        ("float before, padding", "li{padding-left:12px}", float("<li>MMM"), 38.0, 0.0),
        ("float before, wide padding", "li{padding-left:70px}", float("<li>MMM"), 0.0, 0.0),
        ("float before, block", "", float("<li><p style='padding-left:20px'>MMM</p>"), 50.0, 0.0),
        ("float that ends above the line", "li{padding-top:18px}", float("<li>MMM"), 0.0, 18.0),
        ("float that ends in the line", "li{padding-top:10px}", float("<li>MMM"), 50.0, 10.0),
        ("float in the item", "", "<li><span style='float:left;width:30px;height:15px'></span>MMM".to_string(), 0.0, 0.0),
        (
            "float before and in the item",
            "",
            float("<li><span style='float:left;width:30px;height:15px'></span>MMM"),
            50.0,
            0.0,
        ),
    ];
    let mut wrong = Vec::new();
    for kind in KINDS {
        let plain = outside_markers(kind, "", "<li>MMM");
        assert_eq!(plain.len(), 1, "{kind}");
        for (name, css, items, right, down) in &cases {
            let got: Vec<(f32, f32)> =
                outside_markers(kind, css, items).iter().map(|m| (m.0 - plain[0].0, m.2 - plain[0].2)).collect();
            if got.len() != 1 || (got[0].0 - right).abs() > 0.5 || (got[0].1 - down).abs() > 0.5 {
                wrong.push(format!("{kind}, {name}: {got:?}, Chrome {:?}", (right, down)));
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// Right to left, a marker hangs off the item's right edge, as far as it does off the left one.
#[test]
fn an_outside_marker_of_a_right_to_left_item_hangs_off_its_right_edge() {
    const LIST: &str = "ul{direction:rtl;padding:0 100px 0 0;width:300px}";
    const FLOAT: &str = "<div style='float:right;width:150px;height:15px;margin-right:-100px'></div>";
    let mut wrong = Vec::new();
    for kind in KINDS {
        let plain = outside_markers(kind, "", "<li>MMM");
        // The item's box ends at 300; Chrome 148's disc is 311 to 316, its image 307 to 317.
        for (name, css, items, edge) in [
            ("plain", "", "<li>MMM".to_string(), 300.0),
            ("right padding", "li{padding-right:12px}", "<li>MMM".to_string(), 300.0),
            ("right border", "li{border-right:7px solid}", "<li>MMM".to_string(), 300.0),
            ("right margin", "li{margin-right:30px}", "<li>MMM".to_string(), 270.0),
            ("float before", "", format!("{FLOAT}<li>MMM"), 250.0),
        ] {
            let got = outside_markers(kind, &format!("{LIST}{css}"), &items);
            let want = (edge + 100.0 - plain[0].1, edge + 100.0 - plain[0].0);
            if got.len() != 1 || (got[0].0 - want.0).abs() > 0.5 || (got[0].1 - want.1).abs() > 0.5 {
                wrong.push(format!("{kind}, {name}: {got:?}, Chrome {want:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    let texts = |style: &str| -> Vec<String> {
        painted(&format!("<!doctype html><style>ul{{direction:rtl;{style}}}</style><ul><li>MMM</ul>"))
            .iter()
            .filter_map(|c| match c {
                DisplayCommand::Text { text, .. } if text != "MMM" => Some(text.clone()),
                _ => None,
            })
            .collect()
    };
    assert_eq!(texts("list-style:decimal"), [" .1"]);
    assert_eq!(texts("list-style:'(a) '"), [" (a)"]);
}
