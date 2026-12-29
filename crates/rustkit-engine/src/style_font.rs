//! `font-variation-settings`, `font-optical-sizing` and `font-stretch` in the cascade: they are kept
//! with the family list (`rustkit_css::font_options`).

use super::*;
use rustkit_css::font_options::parse_font_variation_settings;

/// One of the three declared; a value it does not take changes nothing.
pub(crate) fn apply_option(style: &mut ComputedStyle, property: &str, value: &str) {
    match property {
        "font-variation-settings" => {
            if let Some(variations) = parse_font_variation_settings(value) {
                style.update_font_options(|o| o.variations = variations);
            }
        }
        "font-optical-sizing" => match value.trim().to_ascii_lowercase().as_str() {
            "auto" => style.update_font_options(|o| o.optical_sizing = true),
            "none" => style.update_font_options(|o| o.optical_sizing = false),
            _ => {}
        },
        _ => {
            if let Some(stretch) = rustkit_css::font_stretch_percent(value) {
                style.update_font_options(|o| o.stretch = stretch);
            }
        }
    }
}

/// The families of a `font` shorthand. It resets the three; only the stretch can be given in it.
pub(crate) fn apply_shorthand_families(style: &mut ComputedStyle, parts: &FontShorthand) {
    style.font_family = parse_font_family_list(&parts.family);
    // `normal` may stand for any of the four values before the size.
    let mut words = parts.prefix.iter().filter(|word| !word.eq_ignore_ascii_case("normal"));
    if let Some(stretch) = words.find_map(|word| rustkit_css::font_stretch_percent(word)) {
        style.update_font_options(|o| o.stretch = stretch);
    }
}

/// `property` as `from` has it, for the CSS-wide keywords.
pub(crate) fn copy_option(style: &mut ComputedStyle, from: &ComputedStyle, property: &str) {
    let from_options = from.font_options();
    if property == "font-stretch" {
        style.font_stretch = from.font_stretch;
    }
    style.update_font_options(|o| match property {
        "font-variation-settings" => o.variations = from_options.variations,
        "font-optical-sizing" => o.optical_sizing = from_options.optical_sizing,
        _ => o.stretch = from_options.stretch,
    });
}
