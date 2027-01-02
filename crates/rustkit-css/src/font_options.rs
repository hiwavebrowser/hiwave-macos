//! Font properties beyond family, size, weight and style (`font-variation-settings`,
//! `font-optical-sizing`, `font-stretch`), carried to the shaper and the rasterizer.
//!
//! They travel as one last entry of the family list ([`FontOptions::entry`], which no family can be
//! named). Every cache of shaped text, metrics and glyphs is keyed by the list, so none can answer
//! text of one setting with another's; text that sets none of these pays nothing.

use std::borrow::Cow;

/// Starts the options' entry in a family list. [`FontOptions::entry`] is its only writer: every list
/// a page writes goes through [`family_text`].
pub const OPTIONS_MARK: char = '\u{1}';

/// The most settings one value keeps, and the most axes read from one font.
pub const MAX_FONT_AXES: usize = 64;

/// Family names a page wrote, without the character that starts the options' entry.
pub fn family_text(names: &str) -> Cow<'_, str> {
    if names.contains(OPTIONS_MARK) {
        Cow::Owned(names.replace(OPTIONS_MARK, "\u{FFFD}"))
    } else {
        Cow::Borrowed(names)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FontOptions {
    /// `font-variation-settings`: axis tag and value, in tag order.
    pub variations: Vec<([u8; 4], f32)>,
    /// `font-optical-sizing: auto`.
    pub optical_sizing: bool,
    /// `font-stretch` in percent.
    pub stretch: f32,
}

impl Default for FontOptions {
    fn default() -> Self {
        FontOptions { variations: Vec::new(), optical_sizing: true, stretch: 100.0 }
    }
}

impl FontOptions {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The options as a family list's last entry.
    pub fn entry(&self) -> String {
        let mut entry = String::from(OPTIONS_MARK);
        for (tag, value) in &self.variations {
            entry.push_str(&format!("v{:08x}={value};", u32::from_be_bytes(*tag)));
        }
        if !self.optical_sizing {
            entry.push_str("o;");
        }
        if self.stretch != 100.0 {
            entry.push_str(&format!("s={};", self.stretch));
        }
        entry
    }

    /// `list` with these options as its last entry; the list itself when they are the defaults.
    pub fn append_to(&self, list: &str) -> String {
        if self.is_default() {
            list.to_string()
        } else {
            format!("{list}, {}", self.entry())
        }
    }

    /// The options a family list carries.
    pub fn of_list(list: &str) -> Option<FontOptions> {
        let at = list.rfind(OPTIONS_MARK)?;
        let mut options = FontOptions::default();
        for item in list[at + 1..].split(';') {
            if let Some((tag, value)) = item.strip_prefix('v').and_then(|v| v.split_once('=')) {
                let (Ok(tag), Ok(value)) = (u32::from_str_radix(tag, 16), value.parse()) else { continue };
                options.variations.push((tag.to_be_bytes(), value));
            } else if item == "o" {
                options.optical_sizing = false;
            } else if let Some(stretch) = item.strip_prefix("s=").and_then(|s| s.parse().ok()) {
                options.stretch = stretch;
            }
        }
        Some(options)
    }

    /// `list` without its options entry.
    pub fn strip(list: &str) -> &str {
        match list.rfind(OPTIONS_MARK) {
            Some(at) => list[..at].trim_end().trim_end_matches(','),
            None => list,
        }
    }
}

/// `font-variation-settings`: `normal` (no settings) or `"wght" 650, "GRAD" 88`. The last value of
/// a repeated axis counts, and they are kept in tag order, as Chrome 148 reads them back; past
/// [`MAX_FONT_AXES`] tags the rest are dropped. None when invalid.
pub fn parse_font_variation_settings(value: &str) -> Option<Vec<([u8; 4], f32)>> {
    let mut settings: Vec<([u8; 4], f32)> = Vec::new();
    for (tag, rest) in tagged_settings(value)? {
        let number = rest.parse().ok().or_else(|| crate::parse_number_expression(rest)).filter(|n: &f32| n.is_finite())?;
        settings.push((tag, number));
    }
    // Stable: values of one tag stay in the order written.
    settings.sort_by(|a, b| {
        count_look();
        a.0.cmp(&b.0)
    });
    settings.dedup_by(|later, kept| {
        count_look();
        let same = later.0 == kept.0;
        if same {
            kept.1 = later.1;
        }
        same
    });
    settings.truncate(MAX_FONT_AXES);
    Some(settings)
}

#[cfg(test)]
thread_local! {
    static LOOKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts the settings a parse looks at, for the test of its cost.
fn count_look() {
    #[cfg(test)]
    LOOKS.with(|looks| looks.set(looks.get() + 1));
}

/// Whether `value` is not one the font axis property `name` takes. False for any other property, and
/// for what only the cascade can tell (`var()`, the CSS-wide keywords).
pub fn is_invalid(name: &str, value: &str) -> bool {
    let valid: fn(&str) -> bool = match name {
        "font-variation-settings" => |v| parse_font_variation_settings(v).is_some(),
        "font-stretch" => |v| crate::font_stretch_percent(v).is_some(),
        "font-optical-sizing" => |v| matches!(v, "auto" | "none"),
        _ => return false,
    };
    let lower = value.trim().to_ascii_lowercase();
    let cascade = matches!(lower.as_str(), "inherit" | "initial" | "unset" | "revert" | "revert-layer");
    !cascade && !lower.contains("var(") && !valid(if name == "font-variation-settings" { value } else { &lower })
}

/// The settings as `getComputedStyle` reads them.
pub fn font_variation_settings_text(settings: &[([u8; 4], f32)]) -> String {
    if settings.is_empty() {
        return "normal".to_string();
    }
    let one = |(tag, value): &([u8; 4], f32)| {
        let tag = String::from_utf8_lossy(tag).replace('\\', "\\\\").replace('"', "\\\"");
        format!("\"{tag}\" {value}")
    };
    settings.iter().map(one).collect::<Vec<_>>().join(", ")
}

/// The comma-separated `"tag" rest` items of a settings property; empty for `normal`.
fn tagged_settings(value: &str) -> Option<Vec<([u8; 4], &str)>> {
    let mut rest = value.trim();
    if rest.eq_ignore_ascii_case("normal") {
        return Some(Vec::new());
    }
    let mut items = Vec::new();
    loop {
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let close = rest[1..].find(quote)? + 1;
        let tag: [u8; 4] = rest[1..close].as_bytes().try_into().ok()?;
        if !tag.iter().all(|b| (0x20..=0x7E).contains(b)) {
            return None;
        }
        let after = &rest[close + 1..];
        let (item, next) = match after.split_once(',') {
            Some((item, next)) => (item, Some(next)),
            None => (after, None),
        };
        items.push((tag, item.trim()));
        match next {
            Some(next) => rest = next.trim_start(),
            None => return Some(items),
        }
    }
}

impl crate::ComputedStyle {
    /// The family list alone, as `getComputedStyle` reads it.
    pub fn font_families(&self) -> &str {
        FontOptions::strip(&self.font_family)
    }

    /// Set the family list and keep the options.
    pub fn set_font_families(&mut self, list: &str) {
        self.font_family = self.font_options().append_to(list);
    }

    pub fn font_options(&self) -> FontOptions {
        FontOptions::of_list(&self.font_family).unwrap_or_default()
    }

    /// Change the options and keep the family list.
    pub fn update_font_options(&mut self, change: impl FnOnce(&mut FontOptions)) {
        let mut options = self.font_options();
        change(&mut options);
        self.font_family = options.append_to(self.font_families());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_carries_its_options() {
        let options = FontOptions {
            variations: vec![(*b"wght", 650.5), (*b"a,;=", -3.0)],
            optical_sizing: false,
            stretch: 62.5,
        };
        let list = options.append_to("Inter, \"Helvetica Neue\"");
        assert_eq!(FontOptions::default().append_to("Inter"), "Inter");
        assert_eq!(FontOptions::of_list(&list), Some(options));
        assert_eq!(FontOptions::strip(&list), "Inter, \"Helvetica Neue\"");
        assert_eq!(list.split(',').count(), 3, "one entry, whatever the tags are");
        assert!(FontOptions::of_list("Inter").is_none());
        assert_eq!(FontOptions::strip("Inter"), "Inter");
    }

    #[test]
    fn variation_settings_parse_or_are_invalid() {
        let parse = parse_font_variation_settings;
        assert_eq!(parse("normal"), Some(vec![]));
        assert_eq!(parse("\"wght\" 650, 'GRAD' -88.5"), Some(vec![(*b"GRAD", -88.5), (*b"wght", 650.0)]));
        assert_eq!(parse("'wght' calc(400 + 500)"), Some(vec![(*b"wght", 900.0)]));
        assert_eq!(parse("'wght' 9e2"), Some(vec![(*b"wght", 900.0)]));
        assert_eq!(font_variation_settings_text(&parse("'wght' 900, 'wdth' 62.5").unwrap()), "\"wdth\" 62.5, \"wght\" 900");
        assert_eq!(parse("\"wght\" 1, \"wght\" 2"), Some(vec![(*b"wght", 2.0)]));
        for bad in ["", "wght 650", "\"wgh\" 1", "\"wght\"", "\"wght\" 1,", "\"wght\" on", "\"wght\" 9px", "\"wght\" 9, normal"] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    fn many(tags: usize) -> String {
        // Falling tags, each twice: 1, then the value that counts.
        let item = |i: usize| {
            let digit = |n: usize| (b'a' + (n % 26) as u8) as char;
            let tag: String = [i / 17576, i / 676, i / 26, i].map(digit).iter().collect();
            format!("'{tag}' 1, '{tag}' {i}")
        };
        (0..tags).rev().map(item).collect::<Vec<_>>().join(", ")
    }

    #[test]
    fn a_long_value_is_parsed_in_proportion_to_its_length() {
        let looks = |tags| {
            let value = many(tags);
            LOOKS.with(|looks| looks.set(0));
            assert!(parse_font_variation_settings(&value).is_some());
            LOOKS.with(|looks| looks.get())
        };
        let (short, long) = (looks(1_000), looks(8_000));
        assert!(short > 0 && long < 16 * short, "1,000 tags: {short}, 8,000 tags: {long}");
    }

    #[test]
    fn a_value_keeps_a_bounded_number_of_settings() {
        let kept = parse_font_variation_settings(&many(200)).expect("valid");
        assert_eq!(kept.len(), MAX_FONT_AXES);
        assert_eq!((kept[1], kept[63]), ((*b"aaab", 1.0), (*b"aacl", 63.0)), "the first in tag order, last values");
        assert_eq!(parse_font_variation_settings(&many(64)).expect("valid").len(), 64);
    }

    #[test]
    fn a_name_cannot_start_the_options() {
        let list = family_text("Inter, a\u{1}v77676874=900;");
        assert_eq!(list, "Inter, a\u{FFFD}v77676874=900;");
        assert!(FontOptions::of_list(&list).is_none());
        assert_eq!(FontOptions::strip(&list), list);
        assert!(matches!(family_text("Inter"), Cow::Borrowed("Inter")));
    }

    #[test]
    fn only_a_font_axis_value_can_be_invalid() {
        for (name, value) in [("font-variation-settings", "wght 900"), ("font-stretch", "-1%"), ("font-optical-sizing", "on")] {
            assert!(is_invalid(name, value), "{name}: {value}");
        }
        for (name, value) in [
            ("font-variation-settings", "'GRAD' 88"),
            ("font-variation-settings", "var(--axes)"),
            ("font-stretch", "Semi-Condensed"),
            ("font-stretch", "INHERIT"),
            ("font-weight", "rubbish"),
        ] {
            assert!(!is_invalid(name, value), "{name}: {value}");
        }
    }

    #[test]
    fn families_and_options_change_apart() {
        let mut style = crate::ComputedStyle::new();
        style.set_font_families("Inter");
        style.update_font_options(|o| o.optical_sizing = false);
        style.set_font_families("Arial, serif");
        assert_eq!(style.font_families(), "Arial, serif");
        assert!(!style.font_options().optical_sizing);
        style.update_font_options(|o| o.optical_sizing = true);
        assert_eq!(style.font_family, "Arial, serif");
    }
}
