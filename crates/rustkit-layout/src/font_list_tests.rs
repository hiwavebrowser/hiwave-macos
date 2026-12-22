//! Per-character matching through the `font-family` list. Widths and faces are Chrome
//! 148.0.7778.216's on macOS (`CSS.getPlatformFontsForNode` and range rects) for the same lists
//! over the same font files. Ahem has Latin at 1em a glyph; CjkSquare has only 漢 and 字, at 1.5em.
//! Run by `cargo test -p rustkit-layout --lib font_list`.

use crate::text::{FontFamilyChain, ShapedRun, TextShaper};
use rustkit_css::{FontStretch, FontStyle, FontWeight};
use rustkit_text::webfonts::{self, WebFontFace};
use rustkit_text::GlyphFace;
use std::sync::Arc;

const AHEM: &[u8] = include_bytes!("../../rustkit-text/tests/fixtures/Ahem.ttf");
const CJK: &[u8] = include_bytes!("../../rustkit-text/tests/fixtures/CjkSquare.ttf");

fn face(family: &str, data: &[u8], ranges: &[(u32, u32)]) -> WebFontFace {
    WebFontFace {
        family: family.into(),
        weight: 400,
        italic: false,
        range: Default::default(),
        data: Arc::new(data.to_vec()),
        unicode_range: ranges.to_vec(),
    }
}

/// `text` at 20px in `list`, with `faces` installed.
fn shape(tag: &str, faces: &[WebFontFace], list: &str, text: &str) -> ShapedRun {
    assert_eq!(webfonts::install(tag, faces), faces.len(), "every face installs");
    let run = TextShaper::new()
        .shape(text, &FontFamilyChain::from_css_value(list), FontWeight(400), FontStyle::Normal, FontStretch::Normal, 20.0)
        .expect("shapes");
    webfonts::clear();
    run
}

fn advances(run: &ShapedRun) -> Vec<f32> {
    run.glyphs.iter().map(|g| (g.advance * 100.0).round() / 100.0).collect()
}

const HAN: (u32, u32) = (0x4E00, 0x9FFF);

/// x.com's list: a family that covers none of the text comes first. The spaces and the letters are
/// the next family's, and so are the line's metrics.
#[test]
fn a_family_that_covers_none_of_the_text_supplies_nothing() {
    let faces = [face("Emoji", CJK, &[HAN]), face("Body", AHEM, &[])];
    let run = shape("list-first-covers-none", &faces, "Emoji, Body, Helvetica", "XX XX");
    assert_eq!(advances(&run), [20.0; 5]);
    assert_eq!(run.font_family, "Body");
    assert!(run.glyphs.iter().all(|g| g.face == GlyphFace::Primary));
    assert!(crate::GlyphRun::freeze(&run, 0.0).is_some(), "one face: painted as one run");
}

/// Each character of a mixed run takes the first face of the list that has it, wherever in the list
/// that is.
#[test]
fn a_mixed_run_takes_each_character_from_its_own_face() {
    for (tag, list) in [("list-mixed-first", "Han, Body"), ("list-mixed-later", "Body, Han"), ("list-mixed-far", "Body, NoSuchFamily, Han")] {
        let faces = [face("Han", CJK, &[HAN]), face("Body", AHEM, &[])];
        let run = shape(tag, &faces, list, "X\u{6F22}\u{5B57} X");
        assert_eq!(advances(&run), [20.0, 30.0, 30.0, 20.0, 20.0], "{list}");
        assert!(matches!(run.glyphs[1].face, GlyphFace::Listed(_)), "{list}: {:?}", run.glyphs[1].face);
        assert_eq!(run.glyphs[1].face, run.glyphs[2].face);
        assert_eq!(run.glyphs[3].face, GlyphFace::Primary, "{list}: the space is the first available font's");
        assert!(crate::GlyphRun::freeze(&run, 0.0).is_none(), "two faces are not one run");
        let GlyphFace::Listed(number) = run.glyphs[1].face else { unreachable!() };
        let (_, font) = rustkit_text::macos::listed_font(number).expect("held for paint");
        assert_eq!(rustkit_text::macos::glyph_for(&font, '\u{6F22}'), Some(run.glyphs[1].glyph_id));
    }
}

/// The subsets of one family: the same, and text drawn whole from one of them is one run of it.
#[test]
fn subsets_of_one_family_share_a_run() {
    let faces = [face("S", CJK, &[HAN]), face("S", AHEM, &[(0, 0xFF)])];
    let run = shape("list-subsets", &faces, "S", "\u{6F22}X\u{5B57}");
    assert_eq!(advances(&run), [30.0, 20.0, 30.0]);
    let whole = shape("list-subsets-whole", &faces, "S", "\u{6F22}\u{5B57}");
    assert_eq!(advances(&whole), [30.0, 30.0]);
    let frozen = crate::GlyphRun::freeze(&whole, 0.0).expect("one face");
    assert_ne!(Some(frozen.face.id), whole.face.map(|f| f.id), "the CJK subset's run, not the Latin face's");
}

/// A character the face has a glyph for, outside its `unicode-range`, is the next family's.
#[test]
fn a_range_keeps_a_character_off_a_face_that_has_it() {
    let faces = [face("Ascii", AHEM, &[(0x20, 0x7E)])];
    let run = shape("list-range", &faces, "Ascii, Menlo", "X\u{E9}X");
    assert_eq!(advances(&run), [20.0, 12.04, 20.0], "Menlo's é is 0.602em");
}

/// An installed family later in the list comes before the system's fallback.
#[test]
fn an_installed_family_in_the_list_comes_before_the_systems_choice() {
    let run = shape("list-none", &[], "Helvetica, \"Hiragino Mincho ProN\"", "a\u{6F22}");
    let GlyphFace::Listed(number) = run.glyphs[1].face else { panic!("{:?}", run.glyphs[1].face) };
    let (_, font) = rustkit_text::macos::listed_font(number).unwrap();
    assert_eq!(font.family_name(), "Hiragino Mincho ProN");
}

/// Families that only stand in for a generic one are not in the author's list: the system chooses.
#[test]
fn a_generic_familys_stand_ins_supply_no_single_characters() {
    let chain = FontFamilyChain::from_css_value("Georgia, sans-serif");
    let listed: Vec<&str> = chain.listed_families().map(|(_, f)| f).collect();
    assert_eq!(listed, ["Georgia", "Helvetica", "Times"]);
    let chain = FontFamilyChain::from_css_value("sans-serif");
    assert_eq!(chain.listed_families().map(|(_, f)| f).collect::<Vec<_>>(), ["Helvetica"]);
}

/// `VarProbe.ttf`: one glyph per axis, 1em wide at the default. `w` gains 0.5em from wght 400 to 900
/// and loses 0.3em to 100; `d` gains 1em from wdth 100 to 200 and loses 0.5em to 50; `s` gains 0.4em
/// at slnt -20; `o` gains 1.3em from opsz 14 to 144.
const VAR: &[u8] = include_bytes!("../../rustkit-text/tests/fixtures/VarProbe.ttf");

/// The advances of `text` in em, in `faces` (weights, italic, stretch, oblique).
fn var_em(tag: &str, weights: (u16, u16), stretch: (f32, f32), text: &str, weight: u16, style: FontStyle, size: f32) -> Vec<f32> {
    let face = WebFontFace {
        weight: weights.0,
        range: webfonts::FaceRange::new(weights.1, stretch, None, [true; 3]),
        ..face("Var", VAR, &[])
    };
    assert_eq!(webfonts::install(tag, &[face]), 1);
    let run = TextShaper::new()
        .shape(text, &FontFamilyChain::from_css_value("Var"), FontWeight(weight), style, FontStretch::Normal, size)
        .expect("shapes");
    webfonts::clear();
    run.glyphs.iter().map(|g| (g.advance / size * 1000.0).round() / 1000.0).collect()
}

/// A variable face is drawn at the weight asked for, held to the range its rule declares; a rule
/// with one weight holds it there.
#[test]
fn a_variable_face_is_drawn_at_the_weight_asked_for() {
    let normal = (100.0, 100.0);
    let at = |weight, tag: &str| var_em(tag, (200, 800), normal, "wx", weight, FontStyle::Normal, 20.0);
    assert_eq!(at(400, "var-400"), [1.0, 1.0]);
    assert_eq!(at(700, "var-700"), [1.3, 1.0]);
    assert_eq!(at(650, "var-650"), [1.25, 1.0]);
    assert_eq!(at(900, "var-900"), [1.4, 1.0], "800 is as far as the rule goes");
    assert_eq!(at(100, "var-100"), [0.8, 1.0]);
    assert_eq!(var_em("var-one", (400, 400), normal, "w", 700, FontStyle::Normal, 20.0), [1.0]);
    assert_eq!(var_em("var-bold", (700, 700), normal, "w", 700, FontStyle::Normal, 20.0), [1.3], "the rule's own weight");
}

/// A rule that declares no weight or style holds neither axis (Chrome 148: wght 700, slnt -14).
#[test]
fn a_rule_that_declares_nothing_holds_no_axis() {
    assert_eq!(webfonts::install("var-auto", &[face("Var", VAR, &[])]), 1);
    let run = TextShaper::new()
        .shape("wsx", &FontFamilyChain::from_css_value("Var"), FontWeight(700), FontStyle::Italic, FontStretch::Normal, 20.0)
        .expect("shapes");
    webfonts::clear();
    assert_eq!(advances(&run), [26.0, 25.6, 20.0]);
}

/// The optical size axis follows the font size (`font-optical-sizing: auto`), and a rule's width
/// range sets the width axis.
#[test]
fn the_other_axes_follow_the_size_and_the_rule() {
    let em = |tag: &str, stretch, text: &str, size| var_em(tag, (400, 400), stretch, text, 400, FontStyle::Normal, size);
    assert_eq!(em("opsz-14", (100.0, 100.0), "o", 14.0), [1.0]);
    assert_eq!(em("opsz-40", (100.0, 100.0), "o", 40.0), [1.26]);
    assert_eq!(em("wdth-75", (75.0, 75.0), "d", 20.0), [0.75]);
}

/// `font-variation-settings` sets any axis and has the last word over the weight; `font-stretch` and
/// `font-optical-sizing` reach their axes; and text at one setting is never answered with another's.
#[test]
fn the_font_options_set_the_axes() {
    use rustkit_css::font_options::FontOptions;
    let face = WebFontFace {
        range: webfonts::FaceRange::new(900, (50.0, 200.0), None, [true; 3]),
        ..face("Var", VAR, &[])
    };
    assert_eq!(webfonts::install("var-options", &[face]), 1);
    let em = |options: FontOptions, text: &str, weight: u16, size: f32| -> Vec<f32> {
        let chain = FontFamilyChain::from_css_value(&options.append_to("Var, serif"));
        let run = TextShaper::new()
            .shape(text, &chain, FontWeight(weight), FontStyle::Normal, FontStretch::Normal, size)
            .expect("shapes");
        run.glyphs.iter().map(|g| (g.advance / size * 1000.0).round() / 1000.0).collect()
    };
    let set = |variations: &[([u8; 4], f32)]| FontOptions { variations: variations.to_vec(), ..Default::default() };
    assert_eq!(em(FontOptions::default(), "wg", 700, 20.0), [1.3, 1.0]);
    assert_eq!(em(set(&[(*b"wght", 900.0)]), "wg", 700, 20.0), [1.5, 1.0]);
    assert_eq!(em(set(&[(*b"GRAD", 100.0)]), "wg", 700, 20.0), [1.3, 1.1], "the weight stays");
    assert_eq!(em(set(&[(*b"opsz", 144.0)]), "o", 400, 20.0), [2.3]);
    assert_eq!(em(FontOptions { optical_sizing: false, ..Default::default() }, "o", 400, 40.0), [1.0]);
    assert_eq!(em(FontOptions { stretch: 150.0, ..Default::default() }, "d", 400, 20.0), [1.5]);
    assert_eq!(em(FontOptions::default(), "wg", 700, 20.0), [1.3, 1.0]);
    webfonts::clear();
}

/// U+FE0F after a character asks for the emoji face though a listed family has it; U+FE0E, or no
/// selector, does not (Chrome 148: Apple Color Emoji, 22px at 20px, for the first).
#[test]
fn the_emoji_selector_outranks_the_list() {
    let faces = [face("Digits", AHEM, &[(0x30, 0x39)]), face("Body", AHEM, &[])];
    let plain = shape("list-no-selector", &faces, "Digits, Body", "X1");
    assert!(matches!(plain.glyphs[1].face, GlyphFace::Listed(_)), "{:?}", plain.glyphs[1].face);
    let emoji = shape("list-selector", &faces, "Digits, Body", "X1\u{FE0F}");
    assert_eq!(emoji.glyphs[1].face, GlyphFace::Fallback { emoji: true });
}

/// Two rules with the same descriptors: the later one is the family's face, and what it lacks, the
/// space included, comes from the earlier one.
#[test]
fn an_earlier_rule_supplies_what_the_later_one_lacks() {
    let faces = [face("Dup", AHEM, &[]), face("Dup", CJK, &[])];
    let run = shape("list-dup", &faces, "Dup, serif", "X \u{6F22}");
    assert_eq!(advances(&run), [20.0, 20.0, 30.0]);
    assert_eq!(run.glyphs[2].face, GlyphFace::Primary);
}

/// Apple Color Emoji named in the list advances as it does when reached by fallback: 22px at 20px.
#[test]
fn a_listed_apple_emoji_has_chromes_advance() {
    let run = shape("list-emoji", &[face("Body", AHEM, &[])], "Body, \"Apple Color Emoji\"", "X\u{1F600}\u{2764}X");
    assert_eq!(advances(&run), [20.0, 22.0, 22.0, 20.0]);
}
