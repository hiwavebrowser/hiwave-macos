//! Property names Chromium reads as another property (Chrome 148 `css_properties.json5` aliases,
//! measured: tools/parity_oracle/css_alias_cases.json). An alias is resolved when a declaration is
//! parsed: the cascade, the CSSOM and `@supports` only ever see the real name.

// The names are those in Blink `core/css/css_properties.json5`, BSD-3-Clause; see THIRD_PARTY_NOTICES.md.

use std::borrow::Cow;

/// `-webkit-<name>` is `<name>`.
pub const WEBKIT_ALIASES: &[&str] = &[
    "align-content", "align-items", "align-self", "animation", "animation-delay", "animation-direction",
    "animation-duration", "animation-fill-mode", "animation-iteration-count", "animation-name",
    "animation-play-state", "animation-timing-function", "app-region", "appearance", "backface-visibility",
    "background-clip", "background-origin", "background-size", "border-bottom-left-radius",
    "border-bottom-right-radius", "border-radius", "border-top-left-radius", "border-top-right-radius",
    "box-shadow", "box-sizing", "clip-path", "column-count", "column-gap", "column-rule",
    "column-rule-color", "column-rule-style", "column-rule-width", "column-span", "column-width", "columns",
    "filter", "flex", "flex-basis", "flex-direction", "flex-flow", "flex-grow", "flex-shrink", "flex-wrap",
    "font-feature-settings", "hyphenate-character", "justify-content", "mask", "mask-clip", "mask-composite",
    "mask-image", "mask-origin", "mask-position", "mask-repeat", "mask-size", "opacity", "order",
    "perspective", "perspective-origin", "print-color-adjust", "shape-image-threshold", "shape-margin",
    "shape-outside", "text-emphasis", "text-emphasis-color", "text-emphasis-position", "text-emphasis-style",
    "text-size-adjust", "transform", "transform-origin", "transform-style", "transition", "transition-delay",
    "transition-duration", "transition-property", "transition-timing-function", "user-select",
];

/// Aliases whose real name is not the alias without its prefix.
pub const RENAMED_ALIASES: &[(&str, &str)] = &[
    ("-epub-caption-side", "caption-side"),
    ("-epub-text-combine", "-webkit-text-combine"),
    ("-epub-text-emphasis", "text-emphasis"),
    ("-epub-text-emphasis-color", "text-emphasis-color"),
    ("-epub-text-emphasis-style", "text-emphasis-style"),
    ("-epub-text-orientation", "-webkit-text-orientation"),
    ("-epub-text-transform", "text-transform"),
    ("-epub-word-break", "word-break"),
    ("-epub-writing-mode", "-webkit-writing-mode"),
    ("-webkit-border-after", "border-block-end"),
    ("-webkit-border-after-color", "border-block-end-color"),
    ("-webkit-border-after-style", "border-block-end-style"),
    ("-webkit-border-after-width", "border-block-end-width"),
    ("-webkit-border-before", "border-block-start"),
    ("-webkit-border-before-color", "border-block-start-color"),
    ("-webkit-border-before-style", "border-block-start-style"),
    ("-webkit-border-before-width", "border-block-start-width"),
    ("-webkit-border-end", "border-inline-end"),
    ("-webkit-border-end-color", "border-inline-end-color"),
    ("-webkit-border-end-style", "border-inline-end-style"),
    ("-webkit-border-end-width", "border-inline-end-width"),
    ("-webkit-border-start", "border-inline-start"),
    ("-webkit-border-start-color", "border-inline-start-color"),
    ("-webkit-border-start-style", "border-inline-start-style"),
    ("-webkit-border-start-width", "border-inline-start-width"),
    ("-webkit-column-break-after", "break-after"),
    ("-webkit-column-break-before", "break-before"),
    ("-webkit-column-break-inside", "break-inside"),
    ("-webkit-logical-height", "block-size"),
    ("-webkit-logical-width", "inline-size"),
    ("-webkit-margin-after", "margin-block-end"),
    ("-webkit-margin-before", "margin-block-start"),
    ("-webkit-margin-end", "margin-inline-end"),
    ("-webkit-margin-start", "margin-inline-start"),
    ("-webkit-max-logical-height", "max-block-size"),
    ("-webkit-max-logical-width", "max-inline-size"),
    ("-webkit-min-logical-height", "min-block-size"),
    ("-webkit-min-logical-width", "min-inline-size"),
    ("-webkit-padding-after", "padding-block-end"),
    ("-webkit-padding-before", "padding-block-start"),
    ("-webkit-padding-end", "padding-inline-end"),
    ("-webkit-padding-start", "padding-inline-start"),
    ("grid-column-gap", "column-gap"),
    ("grid-gap", "gap"),
    ("grid-row-gap", "row-gap"),
    ("page-break-after", "break-after"),
    ("page-break-before", "break-before"),
    ("page-break-inside", "break-inside"),
    ("word-wrap", "overflow-wrap"),
];

/// The property `name` stands for: lowercased, aliases resolved. A custom property (`--x`) keeps its
/// case.
pub fn canonical_property(name: &str) -> Cow<'_, str> {
    if name.starts_with("--") {
        return Cow::Borrowed(name);
    }
    if name.bytes().any(|b| b.is_ascii_uppercase()) {
        let lower = name.to_ascii_lowercase();
        return Cow::Owned(alias_target(&lower).map(str::to_string).unwrap_or(lower));
    }
    Cow::Borrowed(alias_target(name).unwrap_or(name))
}

/// The real name of a lowercase alias; `None` for a name that is no alias.
fn alias_target(name: &str) -> Option<&str> {
    // Every alias starts with one of these; most properties do not.
    if !matches!(name.as_bytes().first(), Some(b'-' | b'g' | b'p' | b'w')) {
        return None;
    }
    if let Some(plain) = name.strip_prefix("-webkit-") {
        if WEBKIT_ALIASES.binary_search(&plain).is_ok() {
            return Some(plain);
        }
    }
    RENAMED_ALIASES
        .binary_search_by(|(alias, _)| (*alias).cmp(name))
        .ok()
        .map(|i| RENAMED_ALIASES[i].1)
}

/// `value` (without `!important`) of a declaration written as `name`, as the real property reads it.
/// Three aliases keep an older grammar: `-webkit-border-radius: a b` is `a / b`, one length for
/// `-webkit-background-size` is both sizes, and `-webkit-perspective` takes a bare number of pixels.
/// A `var()` is read as the real property.
pub fn alias_value<'a>(name: &str, value: &'a str) -> Cow<'a, str> {
    let v = value.trim();
    if !name.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("-webkit-")) || v.contains("var(") {
        return Cow::Borrowed(value);
    }
    let quirk = |n: &str| name[8..].eq_ignore_ascii_case(n);
    if quirk("border-radius") {
        if let [a, b] = top_level_tokens(v)[..] {
            if !v.contains('/') {
                return Cow::Owned(format!("{a} / {b}"));
            }
        }
    } else if quirk("background-size") {
        if let [one] = top_level_tokens(v)[..] {
            if one.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '.' | '+' | '-')) || one.contains('(') {
                return Cow::Owned(format!("{one} {one}"));
            }
        }
    } else if quirk("perspective") && v.parse::<f32>().is_ok_and(f32::is_finite) {
        return Cow::Owned(format!("{v}px"));
    }
    Cow::Borrowed(value)
}

/// The whitespace-separated tokens of `v`, a function one token; empty when a comma or `/` splits it.
fn top_level_tokens(v: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0usize, None);
    for (i, c) in v.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' | '/' if depth == 0 => return Vec::new(),
            _ => {}
        }
        if depth == 0 && c.is_whitespace() {
            if let Some(from) = start.take() {
                out.push(&v[from..i]);
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(from) = start {
        out.push(&v[from..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_alias_tables_are_sorted() {
        assert!(WEBKIT_ALIASES.windows(2).all(|w| w[0] < w[1]));
        assert!(RENAMED_ALIASES.windows(2).all(|w| w[0].0 < w[1].0));
    }

    /// Chrome 148's serialized names.
    #[test]
    fn an_alias_is_the_real_property_and_nothing_else_is() {
        for (name, want) in [
            ("-webkit-transform", "transform"),
            ("-WebKit-Box-Shadow", "box-shadow"),
            ("-webkit-margin-start", "margin-inline-start"),
            ("-webkit-logical-width", "inline-size"),
            ("grid-gap", "gap"),
            ("grid-column-gap", "column-gap"),
            ("word-wrap", "overflow-wrap"),
            ("page-break-inside", "break-inside"),
            ("-epub-writing-mode", "-webkit-writing-mode"),
            ("COLOR", "color"),
            // Properties of their own.
            ("-webkit-box-flex", "-webkit-box-flex"),
            ("-webkit-box-orient", "-webkit-box-orient"),
            ("-webkit-line-clamp", "-webkit-line-clamp"),
            ("-webkit-text-fill-color", "-webkit-text-fill-color"),
            // Not properties in Chrome.
            ("-webkit-hyphens", "-webkit-hyphens"),
            ("-webkit-backdrop-filter", "-webkit-backdrop-filter"),
            ("-moz-transform", "-moz-transform"),
            ("--Webkit", "--Webkit"),
        ] {
            assert_eq!(canonical_property(name), want, "{name}");
        }
    }

    #[test]
    fn the_older_grammars_of_three_aliases() {
        for (name, value, want) in [
            ("-webkit-border-radius", "10px 20px", "10px / 20px"),
            ("-webkit-border-radius", "10px 20px 5px", "10px 20px 5px"),
            ("-webkit-border-radius", "10px 20px / 5px", "10px 20px / 5px"),
            ("-webkit-border-radius", "calc(1px + 2px)", "calc(1px + 2px)"),
            ("-webkit-border-radius", "var(--a) 2px", "var(--a) 2px"),
            ("-webkit-border-top-left-radius", "10px 20px", "10px 20px"),
            ("border-radius", "10px 20px", "10px 20px"),
            ("-webkit-background-size", "10px", "10px 10px"),
            ("-webkit-background-size", "cover", "cover"),
            ("-webkit-background-size", "10px, 50%", "10px, 50%"),
            ("background-size", "10px", "10px"),
            ("-webkit-perspective", "500", "500px"),
            ("-webkit-perspective", "none", "none"),
            ("perspective", "500", "500"),
        ] {
            assert_eq!(alias_value(name, value), want, "{name}: {value}");
        }
    }
}
