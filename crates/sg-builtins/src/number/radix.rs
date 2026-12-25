// Copyright 2011 the V8 project authors. All rights reserved.
//
// This file is a Rust adaptation, made in 2026, of two functions of V8 14.8's `src/numbers/conversions.cc`. V8's
// licence (BSD-3-Clause, `LICENSE.v8`) is reproduced in THIRD_PARTY_NOTICES.md.

//! Numbers in the bases that are not ten, where the language leaves the digits open.
//!
//! The standard asks only for an approximation of a fraction in base 3 or 36, and of a long whole number read in such
//! a base. Pages see Chrome's: arithmetic without rounding gives other digits for more than half of the fractions. So
//! the steps here are V8's, in doubles and in V8's order; docs/CHROME-DERIVED-CODE.md lists them. Nothing else of
//! `Number` comes from there.

/// The digit `d` of a base up to 36.
fn letter(d: u32) -> u8 {
    char::from_digit(d, 36).map_or(b'0', |c| c as u8)
}

/// `value`, which is finite and not negative, in `radix`, which is 2 to 36.
pub(super) fn to_text(value: f64, radix: u32) -> String {
    let base = f64::from(radix);
    let mut whole = value.floor();
    let mut fraction = value - whole;
    // Half the distance to the next number: digits smaller than this say nothing about `value`.
    let mut delta = (0.5 * (value.next_up() - value)).max(f64::from_bits(1));
    // The values of the digits after the point.
    let mut digits: Vec<u32> = Vec::new();
    if fraction >= delta {
        loop {
            fraction *= base;
            delta *= base;
            let digit = fraction as u32;
            digits.push(digit);
            fraction -= f64::from(digit);
            if (fraction > 0.5 || fraction == 0.5 && digit % 2 == 1) && fraction + delta > 1.0 {
                // Up by one in the last place, with the carry.
                loop {
                    match digits.pop() {
                        None => {
                            whole += 1.0;
                            break;
                        }
                        Some(d) if d + 1 < radix => {
                            digits.push(d + 1);
                            break;
                        }
                        Some(_) => {}
                    }
                }
                break;
            }
            if fraction < delta {
                break;
            }
        }
    }
    // The whole part, last digit first. Places a double of this size cannot tell apart are zeros.
    let mut text = Vec::new();
    while whole / base >= TWO_TO_53 {
        whole /= base;
        text.push(b'0');
    }
    loop {
        let digit = whole % base;
        text.push(letter(digit as u32));
        whole = (whole - digit) / base;
        if whole <= 0.0 {
            break;
        }
    }
    text.reverse();
    if !digits.is_empty() {
        text.push(b'.');
        text.extend(digits.into_iter().map(letter));
    }
    text.into_iter().map(char::from).collect()
}

/// From here up a double's last bit is worth more than one.
const TWO_TO_53: f64 = 9_007_199_254_740_992.0;

/// The number that `digits` (values below `radix`, the first not zero) are in `radix`: read in parts that fit 32 bits,
/// each added to what came before in doubles.
pub(crate) fn from_digits(digits: impl Iterator<Item = u32>, radix: u32) -> f64 {
    /// A part ends before its multiplier passes this.
    const LARGEST: u32 = u32::MAX / 36;
    let (mut value, mut part, mut multiplier) = (0.0f64, 0u32, 1u32);
    for digit in digits {
        if multiplier * radix > LARGEST {
            value = value * f64::from(multiplier) + f64::from(part);
            (part, multiplier) = (0, 1);
        }
        part = part * radix + digit;
        multiplier *= radix;
    }
    value * f64::from(multiplier) + f64::from(part)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whole_number_keeps_its_digits_in_every_base() {
        for radix in 2..=36 {
            for n in [0u64, 1, 35, 36, 255, 4_294_967_296, 9_007_199_254_740_991] {
                let text = to_text(n as f64, radix);
                assert_eq!(u64::from_str_radix(&text, radix), Ok(n), "{n} in {radix}");
                assert_eq!(from_digits(text.chars().filter_map(|c| c.to_digit(radix)), radix), n as f64, "{text} in {radix}");
            }
        }
    }
}
