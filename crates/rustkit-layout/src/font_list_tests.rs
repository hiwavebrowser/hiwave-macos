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
        weights: None,
        stretches: None,
        variations: Vec::new(),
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
        let (_, font) = rustkit_text::macos_listed::listed_font(number).expect("held for paint");
        assert_eq!(rustkit_text::macos_listed::glyph_for(&font, '\u{6F22}'), Some(run.glyphs[1].glyph_id));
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
    let (_, font) = rustkit_text::macos_listed::listed_font(number).unwrap();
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

/// The same names listed by the author and standing in for a generic family are two lists: neither
/// is answered with the other's shape.
#[test]
fn a_shape_is_kept_apart_by_which_families_stand_in() {
    let generic = FontFamilyChain::from_css_value("sans-serif");
    let mut listed = generic.clone();
    listed.stand_ins = 0;
    let face_of_han = |chain: &FontFamilyChain| {
        let run = TextShaper::new()
            .shape("\u{6F22}", chain, FontWeight(400), FontStyle::Normal, FontStretch::Normal, 20.0)
            .expect("shapes");
        run.glyphs[0].face
    };
    assert_eq!(face_of_han(&generic), GlyphFace::Fallback { emoji: false });
    assert!(matches!(face_of_han(&listed), GlyphFace::Listed(_)), "{:?}", face_of_han(&listed));
    assert_eq!(face_of_han(&generic), GlyphFace::Fallback { emoji: false });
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

/// A letter and its marks are drawn from one face: the first family that has all of them (a font
/// with the composed letter has them), then the system's font for the letter if it has the marks, else
/// the run's own font, with its box for what it lacks. Widths of each character, or letter
/// with its marks, in Chrome 148 at 20px. MarkA has `a` and `e` (1em); MarkB also `é`; MarkC (1.5em)
/// and MarkG (1.2em) have U+0301, G also `é`; MarkD only U+0301; MarkE and MarkF U+0915, F also U+093E.
#[test]
fn a_letter_and_its_marks_come_from_one_face() {
    macro_rules! font {
        ($name:literal) => {
            include_bytes!(concat!("../../rustkit-text/tests/fixtures/", $name, ".ttf"))
        };
    }
    const ASCII: (u32, u32) = (0x20, 0x7E);
    const MARKS: (u32, u32) = (0x300, 0x36F);
    let faces = [
        face("A", font!("MarkA"), &[]),
        face("B", font!("MarkB"), &[]),
        face("C", font!("MarkC"), &[]),
        face("D", font!("MarkD"), &[]),
        face("E", font!("MarkE"), &[]),
        face("F", font!("MarkF"), &[]),
        face("G", font!("MarkG"), &[]),
        face("Gr", font!("MarkG"), &[(0x20, 0xFF)]),
        face("Cr", font!("MarkC"), &[ASCII]),
        face("Sub", font!("MarkC"), &[MARKS]),
        face("Sub", font!("MarkA"), &[ASCII]),
        face("Sub2", font!("MarkC"), &[(0x61, 0x7A), MARKS]),
        face("Sub2", font!("MarkA"), &[ASCII]),
    ];
    let (acute, both) = ("ae\u{301}a", "ae\u{302}\u{301}a");
    let mut wrong = Vec::new();
    for (list, text, chrome) in [
        ("A, C", acute, &[20.0, 30.0, 20.0][..]),
        ("B, C", acute, &[20.0, 20.0, 20.0]),
        ("C", acute, &[30.0, 30.0, 30.0]),
        ("G", acute, &[24.0, 24.0, 24.0]),
        ("Gr, C", acute, &[24.0, 24.0, 24.0]),
        ("Cr, A", acute, &[30.0, 8.88, 30.0]),
        ("Cr, C", acute, &[30.0, 30.0, 30.0]),
        ("Sub", acute, &[20.0, 8.88, 20.0]),
        ("Sub2", acute, &[20.0, 30.0, 20.0]),
        ("A, D", acute, &[20.0, 8.88, 20.0]),
        ("A, Helvetica", acute, &[20.0, 11.12, 20.0]),
        ("A, C", both, &[20.0, 10.34, 20.0]),
        ("A, Helvetica", both, &[20.0, 11.12, 20.0]),
        ("B, Helvetica", both, &[20.0, 11.12, 20.0]),
        ("Helvetica", acute, &[11.12, 11.12, 11.12]),
        ("E, F", "\u{915}\u{93E}", &[60.0]),
        ("E", "\u{915}\u{93E}", &[40.0]),
        ("A, C", "a\u{301}", &[30.0]),
        ("A, C", "\u{301}a", &[0.0, 20.0]),
        ("A, Helvetica", "a\u{20DD}a", &[40.0, 20.0]),
        ("D, A", "a\u{20DD}", &[60.0]),
        ("A, E", "\u{915}\u{302}", &[40.0]),
        ("E", "\u{915}\u{93E}\u{302}", &[60.0]),
        ("serif", "a\u{20DD}", &[23.33]),
        ("serif", "1\u{20E3}", &[24.45]),
        ("A", "e\u{361}a", &[20.0, 20.0]),
        ("serif", "e\u{361}a", &[8.88, 8.88]),
    ] {
        let run = shape("list-marks", &faces, list, text);
        let mut widths: Vec<f32> = Vec::new();
        for (ch, glyph) in text.chars().zip(&run.glyphs) {
            let mark = matches!(ch, '\u{301}' | '\u{302}' | '\u{361}' | '\u{93E}' | '\u{20DD}' | '\u{20E3}');
            match widths.last_mut() {
                Some(last) if mark => *last += glyph.advance,
                _ => widths.push(glyph.advance),
            }
        }
        if widths.len() != chrome.len() || widths.iter().zip(chrome).any(|(w, c)| (w - c).abs() > 0.05) {
            wrong.push(format!("{list}, {text:?}: {widths:?}, Chrome {chrome:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A letter and its marks are walked a fixed number of times, however many marks there are: where
/// the run's own face lacks the marks, and where the letter's lookup finds no face (an emoji).
#[test]
fn a_letters_marks_are_looked_up_once() {
    let faces = [face("A", include_bytes!("../../rustkit-text/tests/fixtures/MarkA.ttf"), &[])];
    for (tag, letter) in [("list-marks-own", "a"), ("list-marks-none", "\u{1F44D}")] {
        let text = format!("{letter}{}", "\u{361}".repeat(10_000));
        let before = crate::list_faces::walked();
        let run = shape(tag, &faces, "A", &text);
        let walked = crate::list_faces::walked() - before;
        assert_eq!(run.glyphs.len(), 10_001);
        assert!((10_001..=80_000).contains(&walked), "{letter}: walked {walked} characters");
    }
}

/// A character drawn from a later family has the element's axis settings there too. `d` in VarProbe
/// is 1.5em wider at `wdth` 200 than at 50.
#[test]
fn a_later_familys_face_stands_at_the_settings_asked_for() {
    use rustkit_css::font_options::{parse_font_variation_settings, FontOptions};
    let faces = [
        face("E", include_bytes!("../../rustkit-text/tests/fixtures/MarkE.ttf"), &[]),
        face("V", include_bytes!("../../rustkit-text/tests/fixtures/VarProbe.ttf"), &[]),
    ];
    let at = |settings: &str| {
        let variations = parse_font_variation_settings(settings).expect("valid");
        let list = FontOptions { variations, ..Default::default() }.append_to("E, V");
        let run = shape("list-axes", &faces, &list, "d");
        (run.glyphs[0].face, run.glyphs[0].advance)
    };
    let ((narrow_face, narrow), (wide_face, wide)) = (at("'wdth' 50"), at("'wdth' 200"));
    assert!(matches!(narrow_face, GlyphFace::Listed(_)), "{narrow_face:?}");
    assert_ne!(narrow_face, wide_face, "paint tells them apart");
    assert!((wide - narrow - 30.0).abs() < 0.05, "{narrow}, {wide}");
}
