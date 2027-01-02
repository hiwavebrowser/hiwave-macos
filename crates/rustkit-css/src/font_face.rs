//! `@font-face` — the at-rule parse.
//!
//! MEASURED BEFORE WRITING (behavioural probe against the real parser, not a
//! reading of it): `@font-face { ... }` **already survives tokenization**. It
//! arrives as an ordinary [`Rule`] whose `selector` is the literal string
//! `"@font-face"`, with every descriptor intact in `declarations`. So the
//! missing piece was never a tokenizer — it is RECOGNITION plus
//! DESCRIPTOR-VALUE parsing, which is what lives here. Recorded because the
//! cost estimate for this quarter was built on "no parse exists at all", and
//! the truth is smaller in a specific way.

use crate::font_options::{family_text, parse_font_variation_settings};
use crate::{Declaration, FontStretch, FontStyle, FontWeight, PropertyValue, Rule, Stylesheet};

/// `font-display` — how a face behaves while its file is still loading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FontDisplayValue {
    #[default]
    Auto,
    Block,
    Swap,
    Fallback,
    Optional,
}

/// A parsed `@font-face` at-rule.
///
/// This is the CSS-level descriptor bag. `rustkit-layout` converts it into its
/// own `FontFaceRule` for the loader — the dependency runs one way only
/// (layout → css), so this crate cannot name the layout type.
///
/// `PartialEq` only, no `Eq`: `FontWeight` is not `Eq` in this crate, and
/// widening it here to satisfy a derive would change a shared type for the
/// convenience of one struct.
#[derive(Debug, Clone, PartialEq)]
pub struct FontFaceRule {
    pub family: String,
    /// The first source the loader can use. It names the face: a rule is the same rule whichever of its
    /// sources its font came from.
    pub src: String,
    /// The usable sources after `src`, in the rule's order: tried when the one before gives no font.
    pub more_src: Vec<String>,
    /// The declared weight; the low end of a declared range.
    pub weight: FontWeight,
    /// The weight range as declared (`700` is 700 to 700), low end first; `None` when the rule
    /// declares no weight. It bounds a variable font's weight axis.
    pub weights: Option<(u16, u16)>,
    /// The `font-stretch` range the rule declares, in hundredths of a percent, low end first.
    pub stretches: Option<(u32, u32)>,
    /// The rule's own `font-variation-settings`, as written; an element's win over them.
    pub variations: Option<String>,
    pub style: FontStyle,
    pub stretch: FontStretch,
    pub unicode_range: Option<String>,
    pub display: FontDisplayValue,
}

/// Split on commas that are not inside parentheses or quotes.
///
/// `url(data:font/woff2;base64,AAAA)` contains a comma INSIDE the parens, and a
/// naive `split(',')` tears such a data URI in half — producing two entries
/// that are each invalid, so a perfectly good inline font silently vanishes.
fn split_top_level_commas(value: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut current = String::new();
    for c in value.chars() {
        match c {
            '"' | '\'' if quote == Some(c) => {
                quote = None;
                current.push(c);
            }
            '"' | '\'' if quote.is_none() => {
                quote = Some(c);
                current.push(c);
            }
            '(' if quote.is_none() => {
                depth += 1;
                current.push(c);
            }
            ')' if quote.is_none() => {
                depth = depth.saturating_sub(1);
                current.push(c);
            }
            ',' if quote.is_none() && depth == 0 => {
                out.push(std::mem::take(&mut current));
            }
            _ => current.push(c),
        }
    }
    if !current.trim().is_empty() {
        out.push(current);
    }
    out
}

/// `name(` at the start of `s` (any case): what is between the parentheses,
/// trimmed, and what follows them.
fn function_arg<'a>(s: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
    let head = s.get(..name.len())?;
    let body = s[name.len()..].strip_prefix('(')?;
    if !head.eq_ignore_ascii_case(name) {
        return None;
    }
    let close = body.find(')')?;
    Some((body[..close].trim(), &body[close + 1..]))
}

/// Whether a `format()` argument names a container the font loader decodes:
/// sfnt (TrueType, OpenType, a collection), WOFF and WOFF2
/// (`rustkit_text::webfonts`). `embedded-opentype` and `svg` are formats, but
/// nothing here reads them; anything else is no format at all. The answers
/// are Chrome 148's: it takes a string in any case or the keyword, and the
/// legacy `-variations` names as strings only.
fn format_is_decodable(arg: &str) -> bool {
    let quoted = arg.len() >= 2
        && [('"', '"'), ('\'', '\'')].iter().any(|(open, close)| arg.starts_with(*open) && arg.ends_with(*close));
    let name = if quoted { &arg[1..arg.len() - 1] } else { arg };
    match name.to_ascii_lowercase().as_str() {
        "woff" | "woff2" | "truetype" | "opentype" | "collection" => true,
        "woff-variations" | "woff2-variations" | "truetype-variations" | "opentype-variations" => quoted,
        _ => false,
    }
}

/// Whether every technology a `tech()` argument lists is one Chrome 148
/// accepts on macOS (the pinned oracle): a source that needs one it does not
/// have (`color-SVG`, `features-graphite`, `incremental`) or does not know is
/// passed over. `features-aat` is accepted there only on macOS.
fn tech_is_supported(arg: &str) -> bool {
    !arg.is_empty()
        && arg.split(',').all(|tech| {
            matches!(
                tech.trim().to_ascii_lowercase().as_str(),
                "variations"
                    | "palettes"
                    | "features-opentype"
                    | "features-aat"
                    | "color-colrv0"
                    | "color-colrv1"
                    | "color-sbix"
                    | "color-cbdt"
            )
        })
}

/// The URL of one `src` entry, when the entry is a source the loader can
/// use: `url(...)`, then an optional `format()` it decodes, then an optional
/// `tech()` it supports, and nothing else.
fn usable_source(entry: &str) -> Option<String> {
    let entry = entry.trim();
    let after_name = entry.get(..3).filter(|name| name.eq_ignore_ascii_case("url")).map(|_| &entry[3..])?;
    let inside = after_name.strip_prefix('(')?.trim_start();
    // A quoted URL ends at its closing quote, so it may hold a `)`.
    let (url, mut rest) = match inside.chars().next() {
        Some(quote @ ('"' | '\'')) => {
            let close = inside[1..].find(quote)?;
            (&inside[1..1 + close], inside[close + 2..].trim_start().strip_prefix(')')?)
        }
        _ => {
            let close = inside.find(')')?;
            (inside[..close].trim(), &inside[close + 1..])
        }
    };
    if url.is_empty() {
        return None;
    }
    rest = rest.trim_start();
    if let Some((format, after)) = function_arg(rest, "format") {
        if !format_is_decodable(format) {
            return None;
        }
        rest = after.trim_start();
    }
    if let Some((tech, after)) = function_arg(rest, "tech") {
        if !tech_is_supported(tech) {
            return None;
        }
        rest = after.trim_start();
    }
    rest.is_empty().then(|| url.to_string())
}

/// Extract the usable font URLs from a `src` descriptor, in its order: the first is the one fetched, and the
/// ones after it are tried when it gives no font.
///
/// `src` is a comma-separated PRIORITY LIST, and entries we cannot use must be
/// SKIPPED rather than aborting the descriptor: `local("Inter")` names an
/// installed face with no URL to fetch, and real stylesheets routinely list
/// `local(...)` first as an optimisation. Treating the first entry as
/// authoritative would drop the webfont on exactly the pages that took care to
/// offer one. The same goes for a `url()` whose `format()` no decoder here
/// reads: the list every icon-font generator writes opens with
/// `url(x.eot?#iefix) format("embedded-opentype")`, and taking it fetched the
/// .eot and never the woff2 after it. A source with no `format()` is tried.
fn fetchable_sources(value: &str) -> Vec<String> {
    split_top_level_commas(value).iter().filter_map(|entry| usable_source(entry)).collect()
}

/// An `@font-face` weight descriptor as a range: one weight, or the two ends a
/// variable font declares (`200 900`), in either order; a decimal is rounded.
/// `None` when it is neither.
fn parse_font_face_weights(value: &str) -> Option<(u16, u16)> {
    let one = |word: &str| match word.to_ascii_lowercase().as_str() {
        "normal" => Some(FontWeight::NORMAL.0),
        "bold" => Some(FontWeight::BOLD.0),
        n => n.parse::<f32>().ok().filter(|w| (1.0..=1000.0).contains(w)).map(|w| w.round() as u16),
    };
    let mut words = value.split_whitespace();
    let first = one(words.next()?)?;
    let second = words.next().map_or(Some(first), one)?;
    words.next().is_none().then_some((first.min(second), first.max(second)))
}

/// `font-stretch`'s keywords and the percentages they stand for.
const STRETCH_KEYWORDS: [(&str, FontStretch, f32); 9] = [
    ("ultra-condensed", FontStretch::UltraCondensed, 50.0),
    ("extra-condensed", FontStretch::ExtraCondensed, 62.5),
    ("condensed", FontStretch::Condensed, 75.0),
    ("semi-condensed", FontStretch::SemiCondensed, 87.5),
    ("normal", FontStretch::Normal, 100.0),
    ("semi-expanded", FontStretch::SemiExpanded, 112.5),
    ("expanded", FontStretch::Expanded, 125.0),
    ("extra-expanded", FontStretch::ExtraExpanded, 150.0),
    ("ultra-expanded", FontStretch::UltraExpanded, 200.0),
];

/// A `font-stretch` value (a keyword or a percentage) in percent.
pub fn font_stretch_percent(value: &str) -> Option<f32> {
    let value = value.trim().to_ascii_lowercase();
    match STRETCH_KEYWORDS.iter().find(|(name, ..)| *name == value) {
        Some((_, _, percent)) => Some(*percent),
        None => value.strip_suffix('%')?.parse().ok().filter(|p: &f32| p.is_finite() && *p >= 0.0),
    }
}

/// The `font-stretch` descriptor, one value or a range, low end first, in hundredths of a percent.
fn parse_font_face_stretches(value: &str) -> Option<(u32, u32)> {
    let one = |word: &str| font_stretch_percent(word).map(|p| (p * 100.0).round() as u32);
    let mut words = value.split_whitespace();
    let first = one(words.next()?)?;
    let second = words.next().map_or(Some(first), one)?;
    words.next().is_none().then_some((first.min(second), first.max(second)))
}

fn specified(decl: &Declaration) -> Option<&str> {
    match &decl.value {
        PropertyValue::Specified(v) => Some(v.trim()),
        _ => None,
    }
}

/// Parse an `@font-face` rule out of a stylesheet rule.
///
/// Returns `None` for any rule that is not `@font-face`, and for an
/// `@font-face` that is INVALID. Per CSS Fonts, a face with no `font-family`
/// or no usable `src` must be IGNORED — dropping it is the specified
/// behaviour, not defensive coding, and keeping it would register a family
/// name that can never resolve to glyphs.
pub fn parse_font_face(rule: &Rule) -> Option<FontFaceRule> {
    // At-rule names are case-insensitive (`@FONT-FACE` is legal) and the
    // tokenizer preserves author whitespace ahead of the block.
    if !rule.selector.trim().eq_ignore_ascii_case("@font-face") {
        return None;
    }

    let mut family: Option<String> = None;
    let mut src: Option<String> = None;
    let mut more_src: Vec<String> = Vec::new();
    let mut weights: Option<(u16, u16)> = None;
    let mut stretches: Option<(u32, u32)> = None;
    let mut variations: Option<String> = None;
    let mut style = FontStyle::Normal;
    let mut stretch = FontStretch::Normal;
    let mut unicode_range: Option<String> = None;
    let mut display = FontDisplayValue::Auto;

    for decl in &rule.declarations {
        let Some(value) = specified(decl) else {
            continue;
        };
        let value = &*crate::spaced(value);
        match decl.property.trim().to_ascii_lowercase().as_str() {
            "font-family" => {
                let name = value.trim_matches(|c| c == '"' || c == '\'').trim();
                if !name.is_empty() {
                    family = Some(family_text(name).into_owned());
                }
            }
            "src" => {
                let mut usable = fetchable_sources(value).into_iter();
                src = usable.next();
                more_src = usable.collect();
            }
            // A value that is no weight leaves an earlier one standing.
            "font-weight" => weights = parse_font_face_weights(value).or(weights),
            "font-style" => {
                style = match value.to_ascii_lowercase().as_str() {
                    "italic" => FontStyle::Italic,
                    "oblique" => FontStyle::Oblique,
                    _ => FontStyle::Normal,
                }
            }
            "font-stretch" => {
                stretches = parse_font_face_stretches(value).or(stretches);
                let keyword = STRETCH_KEYWORDS.iter().find(|(name, ..)| value.eq_ignore_ascii_case(name));
                stretch = keyword.map_or(FontStretch::Normal, |(_, keyword, _)| *keyword);
            }
            "font-variation-settings" if parse_font_variation_settings(value).is_some() => {
                variations = Some(value.to_string());
            }
            "unicode-range" => {
                if !value.is_empty() {
                    unicode_range = Some(value.to_string());
                }
            }
            "font-display" => {
                display = match value.to_ascii_lowercase().as_str() {
                    "block" => FontDisplayValue::Block,
                    "swap" => FontDisplayValue::Swap,
                    "fallback" => FontDisplayValue::Fallback,
                    "optional" => FontDisplayValue::Optional,
                    _ => FontDisplayValue::Auto,
                }
            }
            _ => {}
        }
    }

    Some(FontFaceRule {
        family: family?,
        src: src?,
        more_src,
        weight: weights.map_or(FontWeight::NORMAL, |(low, _)| FontWeight(low)),
        weights,
        stretches,
        variations,
        style,
        stretch,
        unicode_range,
        display,
    })
}

impl Stylesheet {
    /// Every valid `@font-face` rule in this stylesheet, in source order.
    ///
    /// Source order is load-bearing: when two faces declare the same family,
    /// the LATER one wins, so a caller that iterates in a different order
    /// registers the wrong file.
    pub fn font_face_rules(&self) -> Vec<FontFaceRule> {
        self.rules.iter().filter_map(parse_font_face).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(css: &str) -> Stylesheet {
        Stylesheet::parse(css).expect("parse")
    }

    #[test]
    fn a_weight_descriptor_is_one_weight_or_a_range() {
        let weights = |value: &str| {
            let css = format!("@font-face {{ font-family: V; src: url(v.woff2); {value} }}");
            let face = sheet(&css).font_face_rules().remove(0);
            (face.weight.0, face.weights)
        };
        assert_eq!(weights("font-weight: 200 900"), (200, Some((200, 900))));
        assert_eq!(weights("font-weight: 800 200"), (200, Some((200, 800))), "either order");
        assert_eq!(weights("font-weight: normal bold"), (400, Some((400, 700))));
        assert_eq!(weights("font-weight: 700"), (700, Some((700, 700))));
        assert_eq!(weights(""), (400, None), "declares none");
        assert_eq!(weights("font-weight: 200 900 1000"), (400, None), "not a weight");
        assert_eq!(weights("font-weight: 300 500; font-weight: nonsense"), (300, Some((300, 500))));
        assert_eq!(weights("font-weight: 250.4 700.6"), (250, Some((250, 701))));
        assert_eq!(weights("font-weight: 0 1001"), (400, None), "out of range");
    }

    #[test]
    fn a_plain_font_face_parses_every_descriptor() {
        let s = sheet(
            r#"@font-face {
                font-family: "Inter";
                src: url(/fonts/inter.woff2) format("woff2");
                font-weight: 700;
                font-style: italic;
                font-stretch: condensed;
                unicode-range: U+0000-00FF;
                font-display: swap;
            }"#,
        );
        let faces = s.font_face_rules();
        assert_eq!(faces.len(), 1);
        let f = &faces[0];
        assert_eq!(f.family, "Inter", "quotes are stripped from the family");
        assert_eq!(
            f.src, "/fonts/inter.woff2",
            "the URL is extracted from url()"
        );
        assert_eq!(f.weight, FontWeight(700));
        assert_eq!(f.style, FontStyle::Italic);
        assert_eq!(f.stretch, FontStretch::Condensed);
        assert_eq!(f.unicode_range.as_deref(), Some("U+0000-00FF"));
        assert_eq!(f.display, FontDisplayValue::Swap);
    }

    #[test]
    fn a_face_with_no_family_is_dropped() {
        let s = sheet(r#"@font-face { src: url(/a.woff2); }"#);
        assert!(
            s.font_face_rules().is_empty(),
            "a family-less face can never resolve to glyphs; CSS says ignore it"
        );
    }

    #[test]
    fn a_face_with_no_fetchable_src_is_dropped() {
        let s = sheet(r#"@font-face { font-family: "Inter"; src: local("Inter"); }"#);
        assert!(
            s.font_face_rules().is_empty(),
            "local() names an installed face with nothing to fetch"
        );
    }

    #[test]
    fn local_sources_are_skipped_not_fatal() {
        // The shape real stylesheets ship: local() first as an optimisation,
        // url() as the fallback. Treating entry one as authoritative would
        // drop the webfont on exactly the pages that offered one.
        let s = sheet(
            r#"@font-face {
                font-family: Inter;
                src: local("Inter"), url(/fonts/inter.woff2) format("woff2");
            }"#,
        );
        let faces = s.font_face_rules();
        assert_eq!(faces.len(), 1);
        assert_eq!(faces[0].src, "/fonts/inter.woff2");
    }

    /// The `src` a face with this descriptor value ends up with.
    fn picked(src: &str) -> Option<String> {
        let s = sheet(&format!("@font-face {{ font-family: T; src: {src}; }}"));
        s.font_face_rules().into_iter().next().map(|f| f.src)
    }

    #[test]
    fn the_usable_sources_after_the_first_are_kept_in_their_order() {
        // The first names the face and is the one fetched; the ones after it are for when it gives no font.
        // What is skipped for the first is skipped for them too.
        let faces = sheet(
            r#"@font-face { font-family: T; src: local("T"), url(/a.woff2) format("woff2"),
                url(/a.eot) format("embedded-opentype"), url(/a.woff) format("woff"), nonsense, url(/a.ttf); }
               @font-face { font-family: One; src: url(/one.ttf); }"#,
        )
        .font_face_rules();
        assert_eq!(faces[0].src, "/a.woff2");
        assert_eq!(faces[0].more_src, ["/a.woff", "/a.ttf"]);
        assert_eq!(faces[1].src, "/one.ttf");
        assert!(faces[1].more_src.is_empty());
    }

    #[test]
    fn a_source_in_a_format_nothing_here_decodes_is_skipped() {
        // The list every icon-font generator writes. Taking the first url()
        // fetched the .eot, which no decoder here reads, and never the woff2.
        assert_eq!(
            picked(
                r#"url(/a.eot?#iefix) format("embedded-opentype"), url(/a.woff2) format("woff2"),
                   url(/a.woff) format("woff"), url(/a.ttf) format("truetype")"#
            )
            .as_deref(),
            Some("/a.woff2")
        );
        assert_eq!(picked(r#"url(/a.svg#T) format("svg"), url(/a.ttf) format("truetype")"#).as_deref(), Some("/a.ttf"));
        assert_eq!(picked(r#"url(/a.xyz) format("xyz"), url(/a.woff) format("woff")"#).as_deref(), Some("/a.woff"));
        assert_eq!(picked(r#"url(/a.xyz) format(""), url(/a.woff) format("woff")"#).as_deref(), Some("/a.woff"));
        // The first format that decodes wins, not the smallest file.
        assert_eq!(picked(r#"url(/a.woff) format("woff"), url(/a.woff2) format("woff2")"#).as_deref(), Some("/a.woff"));
        // Nothing usable: the face is dropped, as one with no src.
        assert_eq!(picked(r#"url(/a.eot) format("embedded-opentype"), url(/a.svg) format("svg")"#), None);
    }

    #[test]
    fn every_format_the_loader_decodes_is_taken() {
        for (format, file) in [
            (r#""truetype""#, "/a.ttf"),
            (r#""opentype""#, "/a.otf"),
            (r#""collection""#, "/a.ttc"),
            (r#""woff""#, "/a.woff"),
            (r#""woff2""#, "/a.woff2"),
            (r#""WOFF2""#, "/a.woff2"),
            ("'woff2'", "/a.woff2"),
            ("woff2", "/a.woff2"),
            ("truetype", "/a.ttf"),
            (r#""woff2-variations""#, "/a.woff2"),
            (r#""woff-variations""#, "/a.woff"),
            (r#""truetype-variations""#, "/a.ttf"),
            (r#""opentype-variations""#, "/a.otf"),
        ] {
            let src = format!("url({file}) format({format}), url(/fallback.bin)");
            assert_eq!(picked(&src).as_deref(), Some(file), "format({format})");
        }
        // The legacy `-variations` names are strings only; a keyword that is
        // no format, an empty format() and two formats are not sources.
        for format in ["woff2-variations", "warp", "", r#""woff2", "woff""#, "embedded-opentype", "svg"] {
            let src = format!("url(/a.woff2) format({format}), url(/b.woff)");
            assert_eq!(picked(&src).as_deref(), Some("/b.woff"), "format({format})");
        }
    }

    #[test]
    fn a_source_with_no_format_is_tried() {
        assert_eq!(picked(r#"url(/a.woff2), url(/b.woff) format("woff")"#).as_deref(), Some("/a.woff2"));
        assert_eq!(picked(r#"url(/a.eot) format("embedded-opentype"), url(/b.woff2)"#).as_deref(), Some("/b.woff2"));
        assert_eq!(picked(r#"URL(/a.woff) FORMAT("woff")"#).as_deref(), Some("/a.woff"));
    }

    #[test]
    fn tech_is_a_requirement_the_source_must_meet() {
        for tech in [
            "variations",
            "VARIATIONS",
            "palettes",
            "features-opentype",
            "color-COLRv0",
            "color-COLRv1",
            "color-sbix",
            "color-CBDT",
            "variations, palettes",
        ] {
            let src = format!("url(/a.woff2) format(woff2) tech({tech}), url(/b.woff)");
            assert_eq!(picked(&src).as_deref(), Some("/a.woff2"), "tech({tech})");
        }
        for tech in ["color-SVG", "features-graphite", "incremental", "warp-drive", "variations, incremental", ""] {
            let src = format!("url(/a.woff2) format(woff2) tech({tech}), url(/b.woff)");
            assert_eq!(picked(&src).as_deref(), Some("/b.woff"), "tech({tech})");
        }
        assert_eq!(picked("url(/a.woff2) tech(variations), url(/b.woff)").as_deref(), Some("/a.woff2"));
    }

    #[test]
    fn an_entry_that_is_no_source_is_skipped_alone() {
        assert_eq!(picked(r#"warp(/a.woff2), url(/b.woff) format("woff")"#).as_deref(), Some("/b.woff"));
        assert_eq!(picked(r#"url(/a.woff2) format("woff2") warp, url(/b.woff)"#).as_deref(), Some("/b.woff"));
        // A `)` inside a quoted url does not end it.
        assert_eq!(
            picked(r#"url("/a).eot") format("embedded-opentype"), url("/b).woff") format("woff")"#).as_deref(),
            Some("/b).woff")
        );
        assert_eq!(
            picked(r#"url(data:application/vnd.ms-fontobject;base64,AAAA,BBBB) format("embedded-opentype"), url(/b.woff)"#)
                .as_deref(),
            Some("/b.woff")
        );
    }

    #[test]
    fn a_data_uri_survives_its_own_commas() {
        // base64 payloads contain commas inside url(); a naive split(',')
        // tears the URI in half and the font vanishes with no error anywhere.
        let s = sheet(
            r#"@font-face {
                font-family: Embedded;
                src: url(data:font/woff2;base64,AAAA,BBBB) format("woff2");
            }"#,
        );
        let faces = s.font_face_rules();
        assert_eq!(faces.len(), 1);
        assert_eq!(faces[0].src, "data:font/woff2;base64,AAAA,BBBB");
    }

    #[test]
    fn a_weight_range_is_filed_under_its_low_end() {
        let s =
            sheet(r#"@font-face { font-family: Var; src: url(/v.woff2); font-weight: 400 700; }"#);
        assert_eq!(s.font_face_rules()[0].weight, FontWeight(400));
    }

    #[test]
    fn the_at_rule_name_is_case_insensitive() {
        let s = sheet(r#"@FONT-FACE { font-family: Loud; src: url(/l.woff2); }"#);
        assert_eq!(s.font_face_rules().len(), 1, "@FONT-FACE is legal CSS");
    }

    #[test]
    fn ordinary_rules_are_not_font_faces() {
        let s = sheet(r#"body { color: red; } @font-face { font-family: A; src: url(/a.woff2); }"#);
        let faces = s.font_face_rules();
        assert_eq!(faces.len(), 1, "only the at-rule is a face");
        assert_eq!(faces[0].family, "A");
    }

    #[test]
    fn faces_come_back_in_source_order() {
        // Later wins for a duplicate family, so order is not cosmetic.
        let s = sheet(
            r#"@font-face { font-family: Dup; src: url(/first.woff2); }
               @font-face { font-family: Dup; src: url(/second.woff2); }"#,
        );
        let faces = s.font_face_rules();
        assert_eq!(faces.len(), 2);
        assert_eq!(faces[0].src, "/first.woff2");
        assert_eq!(faces[1].src, "/second.woff2");
    }

    #[test]
    fn omitted_descriptors_take_their_initial_values() {
        let s = sheet(r#"@font-face { font-family: Bare; src: url(/b.woff2); }"#);
        let f = &s.font_face_rules()[0];
        assert_eq!(f.weight, FontWeight::NORMAL);
        assert_eq!(f.style, FontStyle::Normal);
        assert_eq!(f.stretch, FontStretch::Normal);
        assert_eq!(f.unicode_range, None);
        assert_eq!(f.display, FontDisplayValue::Auto);
    }
}
