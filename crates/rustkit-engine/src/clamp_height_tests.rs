//! `height` given by a comparison function (`min()`, `max()`, `clamp()`).
//!
//! perplexity's spacer `md:h-[clamp(10rem,calc(60vh-10rem),40vh)]` laid out
//! at its content height, as if the declaration were `auto` (an empty spacer
//! stayed 0 tall). Chrome 148 at 1280x800 gives it 320px. Each row below
//! isolates one piece of that value; the viewport is 800x600, so 60vh = 360,
//! 40vh = 240, 10rem = 160 and calc(60vh - 10rem) = 200.

use super::*;
use rustkit_layout::{Dimensions, Rect};

fn by_id<'a>(b: &'a LayoutBox, id: &str) -> Option<&'a LayoutBox> {
    if b.identity
        .as_ref()
        .is_some_and(|i| i.selector == format!("#{id}"))
    {
        return Some(b);
    }
    b.children.iter().find_map(|c| by_id(c, id))
}

fn laid_out(body: &str) -> LayoutBox {
    let e = Engine::new(EngineConfig::default()).expect("engine");
    let html = format!(r#"<!doctype html><html><body style="margin: 0">{body}</body></html>"#);
    let d = Document::parse_html(&html).expect("parse");
    let mut root = e.build_layout_from_document(&d, &[]);
    root.set_viewport(800.0, 600.0);
    root.layout_with_collapse(
        &Dimensions {
            content: Rect::new(0.0, 0.0, 800.0, 0.0),
            ..Default::default()
        },
        &mut rustkit_layout::MarginCollapseContext::new(),
        &mut rustkit_layout::FloatContext::new(),
    );
    root
}

fn heights_wrong(rows: &[(&str, &str, f32)]) -> Vec<String> {
    let body: String = rows
        .iter()
        .map(|(id, height, _)| format!(r#"<div id="{id}" style="height: {height}">x</div>"#))
        .collect();
    let root = laid_out(&body);
    rows.iter()
        .filter_map(|(id, height, want)| {
            let b = by_id(&root, id).unwrap_or_else(|| panic!("#{id} has no box"));
            let got = b.dimensions.content.height;
            ((got - want).abs() > 0.5).then(|| format!("height: {height} -> {got}, want {want}"))
        })
        .collect()
}

/// The pieces that already worked on their own: the split's control rows.
#[test]
fn units_and_calc_heights_resolve() {
    let wrong = heights_wrong(&[
        ("vh", "60vh", 360.0),
        ("rem", "10rem", 160.0),
        ("calc", "calc(60vh - 10rem)", 200.0),
    ]);
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn clamp_min_and_max_heights_resolve() {
    let wrong = heights_wrong(&[
        ("clamp-px", "clamp(160px, 200px, 240px)", 200.0),
        ("clamp-units", "clamp(10rem, 200px, 40vh)", 200.0),
        ("clamp-calc-px", "clamp(160px, calc(360px - 160px), 240px)", 200.0),
        ("clamp-calc", "clamp(10rem, calc(60vh - 10rem), 40vh)", 200.0),
        ("clamp-low", "clamp(10rem, calc(20vh - 10rem), 40vh)", 160.0),
        ("clamp-high", "clamp(10rem, calc(100vh - 10rem), 40vh)", 240.0),
        ("min", "min(50vh, 100px)", 100.0),
        ("max", "max(50vh, 100px)", 300.0),
    ]);
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// The perplexity shape: an empty spacer, no content to fall back on.
#[test]
fn an_empty_clamp_height_spacer_is_not_zero() {
    let root = laid_out(
        r#"<div id="spacer" style="height: clamp(10rem, calc(60vh - 10rem), 40vh)"></div><div id="after">x</div>"#,
    );
    let spacer = by_id(&root, "spacer").expect("spacer box");
    assert_eq!(spacer.dimensions.content.height, 200.0);
    let after = by_id(&root, "after").expect("after box");
    assert_eq!(after.dimensions.content.y, 200.0);
}

/// A percentage inside the function against an auto-height parent: the
/// percentage has no definite base, so Chrome treats the whole height as
/// `auto` (css-sizing-3 §5.2.1: "behaves as auto"). Content height stands.
#[test]
fn a_clamp_height_with_a_percentage_in_an_auto_parent_is_auto() {
    let root = laid_out(
        r#"<div><div id="p" style="height: clamp(10px, 50%, 300px); line-height: 18px">x</div></div>"#,
    );
    let p = by_id(&root, "p").expect("p box");
    assert_eq!(p.dimensions.content.height, 18.0);
}

/// A clamp() height without a percentage is definite, so it is the base a
/// child's percentage height resolves against.
#[test]
fn a_clamp_height_is_a_definite_base_for_a_percentage_child() {
    let root = laid_out(
        r#"<div style="height: clamp(10rem, calc(60vh - 10rem), 40vh)"><div id="half" style="height: 50%"></div></div>"#,
    );
    let half = by_id(&root, "half").expect("half box");
    assert_eq!(half.dimensions.content.height, 100.0);
}
