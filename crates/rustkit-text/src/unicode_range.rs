//! The `unicode-range` descriptor.

/// A `unicode-range` descriptor's value as inclusive code point ranges:
/// `U+0460-052F`, `U+20B4`, `U+4??` (wildcards). A malformed item is
/// dropped, not the descriptor; an empty result means "no ranges declared".
pub fn parse_unicode_range(value: &str) -> Vec<(u32, u32)> {
    let hex = |h: &str| (!h.is_empty() && h.len() <= 6).then(|| u32::from_str_radix(h, 16).ok()).flatten();
    value
        .split(',')
        .filter_map(|item| {
            let item = item.trim();
            let body = item.strip_prefix("U+").or_else(|| item.strip_prefix("u+"))?;
            let (lo, hi) = match body.split_once('-') {
                Some((lo, hi)) => (hex(lo)?, hex(hi)?),
                None if body.contains('?') => {
                    (hex(&body.replace('?', "0"))?, hex(&body.replace('?', "F"))?)
                }
                None => (hex(body)?, hex(body)?),
            };
            (lo <= hi).then_some((lo, hi.min(0x10FFFF)))
        })
        .collect()
}

/// Whether a face with these `unicode-range` ranges is a candidate for `ch` (none declared: every
/// character).
pub fn covers(ranges: &[(u32, u32)], ch: char) -> bool {
    ranges.is_empty() || ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&(ch as u32)))
}
