//! LETTER-SPACING hanging-space strip (#1491 R1): portable `TextShaper::spaced_width` pins.
//!
//! Headless `letter_spacing_edges_tests` only asserts alignment via a full page; default Linux
//! `--lib` never exercised that trailing collapsible spaces take no letter-/word-spacing when the
//! wrap left them out of `line.width` (Chrome Ahem: `"1 2 3 "` @ `letter-spacing:0.5em` → 150,
//! not 160).

use super::text::{
    PositionedGlyph, ShapedRun, TextDirection, TextMetrics, TextShaper, WrappedLine,
};
use rustkit_css::{FontStretch, FontStyle, FontWeight};
use rustkit_text::GlyphFace;

fn glyph(ch: char, advance: f32) -> PositionedGlyph {
    PositionedGlyph {
        glyph_id: 0,
        x: 0.0,
        y: 0.0,
        advance,
        character: ch,
        cluster: 0,
        face: GlyphFace::Primary,
    }
}

fn run_with(text: &str, advances: &[f32]) -> ShapedRun {
    assert_eq!(text.chars().count(), advances.len());
    let glyphs: Vec<_> = text
        .chars()
        .zip(advances.iter().copied())
        .map(|(ch, advance)| glyph(ch, advance))
        .collect();
    let width: f32 = advances.iter().sum();
    let mut metrics = TextMetrics::with_font_size(20.0);
    metrics.width = width;
    ShapedRun {
        text: text.into(),
        glyphs,
        font_family: "Ahem".into(),
        font_weight: FontWeight::NORMAL,
        font_style: FontStyle::Normal,
        font_stretch: FontStretch::Normal,
        font_size: 20.0,
        metrics,
        direction: TextDirection::Ltr,
        face: None,
    }
}

fn line(run: ShapedRun, width: f32) -> WrappedLine {
    WrappedLine {
        runs: vec![run],
        width,
        start_offset: 0,
        end_offset: 0,
    }
}

#[test]
fn hanging_trailing_spaces_take_no_letter_spacing() {
    // Six glyphs at 20px: "1 2 3 " → unspaced 120; wrap ink without the hang → line.width 100.
    // letter-spacing 10px: six spacings would be +60 → 160; hanging one space drops one → 150.
    let line = line(run_with("1 2 3 ", &[20.0; 6]), 100.0);
    let spaced = TextShaper::new().with_spacing(10.0, 0.0).spaced_width(&line);
    assert!(
        (spaced - 150.0).abs() < 0.01,
        "hanging space must not take letter-spacing: got {spaced}"
    );
}

#[test]
fn hanging_trailing_spaces_take_no_word_spacing_either() {
    let line = line(run_with("1 2 3 ", &[20.0; 6]), 100.0);
    // word-spacing 10 on three whitespace glyphs → +30, then hang drops one → +20 → 120.
    let spaced = TextShaper::new().with_spacing(0.0, 10.0).spaced_width(&line);
    assert!(
        (spaced - 120.0).abs() < 0.01,
        "hanging space must not take word-spacing: got {spaced}"
    );
}

#[test]
fn a_line_that_kept_its_trailing_space_still_spaces_it() {
    // line.width matches the full unspaced run: the trailing space is in the line, not hanging.
    let line = line(run_with("1 2 3 ", &[20.0; 6]), 120.0);
    let spaced = TextShaper::new().with_spacing(10.0, 0.0).spaced_width(&line);
    assert!(
        (spaced - 180.0).abs() < 0.01,
        "kept trailing space still takes letter-spacing: got {spaced}"
    );
}

#[test]
fn zero_spacing_returns_the_line_width() {
    let line = line(run_with("1 2 3 ", &[20.0; 6]), 100.0);
    assert_eq!(TextShaper::new().spaced_width(&line), 100.0);
}
