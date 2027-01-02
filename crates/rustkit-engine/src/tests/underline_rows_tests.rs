//! Where an underline is drawn and how high it is, in whole rows: `tools/parity_oracle/underline_rows.json` has them for
//! eight fonts of macOS in ten sizes, read from Chrome for Testing 148.0.7778.216's picture of each. With the fonts' own
//! thickness, most often 0.05 of the size, a line of less than a pixel between two rows was not to be seen.

#[cfg(target_os = "macos")]
use super::*;
#[cfg(target_os = "macos")]
use rustkit_layout::{Dimensions, DisplayCommand, DisplayList, Rect};

/// The top and the height of each line drawn in `html`.
#[cfg(target_os = "macos")]
fn lines(engine: &Engine, html: &str) -> Vec<(f32, f32)> {
    let document = Document::parse_html(html).expect("parse");
    let mut root = engine.build_layout_from_document(&document, &[]);
    root.layout(&Dimensions { content: Rect::new(0.0, 0.0, 800.0, 0.0), ..Default::default() });
    let commands = DisplayList::build(&root).commands;
    commands.iter().filter_map(|c| match c { DisplayCommand::TextDecoration { y, thickness, .. } => Some((*y, *thickness)), _ => None }).collect()
}

#[test]
#[cfg(target_os = "macos")]
fn an_underline_is_drawn_in_the_rows_of_chrome() {
    let file: serde_json::Value = serde_json::from_str(include_str!("../../../../tools/parity_oracle/underline_rows.json")).unwrap();
    let engine = Engine::new(EngineConfig::default()).expect("engine");
    let mut wrong = Vec::new();
    for (font, sizes) in file["underlines"].as_object().unwrap() {
        for (size, chrome) in sizes.as_object().unwrap() {
            let html = format!("<body style='margin:0'><div style='font:{size}px/80px {font};text-decoration:underline'>xxxx</div></body>");
            let want = (chrome[0].as_f64().unwrap() as f32, chrome[1].as_f64().unwrap() as f32);
            let got = lines(&engine, &html);
            if got != [want] {
                wrong.push(format!("{size}px {font}: {got:?}, Chrome {want:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
#[cfg(target_os = "macos")]
fn a_page_says_how_thick_a_line_is() {
    let file: serde_json::Value = serde_json::from_str(include_str!("../../../../tools/parity_oracle/underline_rows.json")).unwrap();
    let engine = Engine::new(EngineConfig::default()).expect("engine");
    let rows = |style: &str| lines(&engine, &format!("<html style='font-size:20px'><body style='margin:0'><div style='font:16px/80px Arial;text-decoration:{style}'>xxxx</div></body>"));
    for (style, chrome) in file["thickness"].as_object().unwrap() {
        let want = (chrome[0].as_f64().unwrap() as f32, chrome[1].as_f64().unwrap() as f32);
        assert_eq!(rows(style), [want], "{style}");
    }
    for (style, same_as) in [
        ("underline;text-decoration-thickness:3px", "underline 3px"),
        ("underline;text-decoration-thickness:.25rem", "underline .25rem"),
        ("underline;text-decoration-thickness:0.2px", "underline 0"),
        ("underline;text-decoration-thickness:from-font", "underline"),
        ("underline;text-decoration-thickness:5px;text-decoration:underline", "underline"),
    ] {
        assert_eq!(rows(style), rows(same_as), "{style}");
    }
}
