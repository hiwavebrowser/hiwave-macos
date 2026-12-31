//! Where a root `<svg>` puts its viewBox in a box of another shape (SVG 2 §8.2). Expected values are
//! Chrome's (`tools/parity_oracle/svg_root_aspect_cases.json`, `css_cases_log.mjs`).

use rustkit_layout::DisplayCommand;
use rustkit_svg::SvgDocument;

const CASES: &str = include_str!("../../../../tools/parity_oracle/svg_root_aspect_cases.json");

/// What `svg` paints in a `w` x `h` box at `x`, 0.
fn painted(svg: &str, x: f32, w: f32, h: f32) -> Vec<[f32; 4]> {
    let commands = SvgDocument::parse(svg).expect("svg").render(x, 0.0, w, h);
    commands
        .iter()
        .filter_map(|c| match c {
            DisplayCommand::FillRect { rect, .. } => Some([rect.x, rect.y, rect.width, rect.height]),
            _ => None,
        })
        .collect()
}

/// `r` cut to the box, which the painter does and Chrome's `getBoundingClientRect()` does not.
fn inside(r: [f32; 4], w: f32, h: f32) -> [f32; 4] {
    let (x0, y0) = (r[0].max(0.0), r[1].max(0.0));
    [x0, y0, (r[0] + r[2]).min(w) - x0, (r[1] + r[3]).min(h) - y0]
}

#[test]
fn a_view_box_of_another_shape_is_placed_as_in_chrome() {
    let file: serde_json::Value = serde_json::from_str(CASES).unwrap();
    assert_eq!(file["chrome"], "148.0.7778.216");
    let mut wrong = Vec::new();
    for case in file["cases"].as_array().unwrap() {
        let (w, h) = (case["size"][0].as_f64().unwrap() as f32, case["size"][1].as_f64().unwrap() as f32);
        let chrome: Vec<f32> = case["chrome"].as_str().unwrap().split(',').map(|v| v.parse().unwrap()).collect();
        let mut chrome = [chrome[0], chrome[1], chrome[2], chrome[3]];
        if case["name"].as_str().unwrap().contains("slice") {
            chrome = inside(chrome, w, h);
        }
        let got = painted(case["svg"].as_str().unwrap(), 0.0, w, h);
        let near = got.len() == 1 && got[0].iter().zip(chrome).all(|(a, b)| (a - b).abs() < 0.05);
        if !near {
            wrong.push(format!("{}: chrome {chrome:?}, engine {got:?}", case["name"]));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The placement is inside the box, wherever that is, and an empty viewBox paints nothing.
#[test]
fn the_box_moves_the_picture_and_an_empty_view_box_paints_none() {
    let rect = r#"<rect width="24" height="24"/></svg>"#;
    assert_eq!(painted(&format!(r#"<svg viewBox="0 0 24 24">{rect}"#), 100.0, 120.0, 240.0), [[100.0, 60.0, 120.0, 120.0]]);
    assert!(painted(&format!(r#"<svg viewBox="0 0 0 24">{rect}"#), 0.0, 12.0, 24.0).is_empty());
}
