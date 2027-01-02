//! Numbers and whole numbers of a declaration, also those written as `calc()`.

/// A grid line `<integer>` written as `calc()` (`calc(10 - 3 + 1)`, with any
/// `var()` already substituted), rounded to the nearest integer, halves up
/// (css-values-4 §10.9).
pub(crate) fn grid_calc_integer(value: &str) -> Option<i32> {
    let n = rustkit_css::parse_calc_number(value)?;
    Some((n + 0.5).floor().clamp(i32::MIN as f32, i32::MAX as f32) as i32)
}

/// A CSS `<number>` that is not negative. One written as `calc()` is held at 0 (css-values-4 §10.12), any other
/// negative one is invalid.
pub(crate) fn css_number_from_0(value: &str) -> Option<f32> {
    let value = value.trim();
    match value.parse::<f32>() {
        Ok(n) => Some(n).filter(|n| n.is_finite() && *n >= 0.0),
        Err(_) => rustkit_css::parse_calc_number(value).map(|n| n.max(0.0)),
    }
}

/// A CSS `<integer>`, also one written as `calc()` (`calc(1 * -1)`), which is rounded. One that is past the range is
/// held at its end, as in Chrome.
pub(crate) fn css_integer(value: &str) -> Option<i32> {
    let value = value.trim();
    let digits = value.strip_prefix(['-', '+']).unwrap_or(value);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return grid_calc_integer(value);
    }
    let end = if value.starts_with('-') { i32::MIN } else { i32::MAX };
    Some(value.parse().unwrap_or(end))
}
