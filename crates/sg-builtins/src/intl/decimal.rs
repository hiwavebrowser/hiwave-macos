//! A number as its decimal digits, exact, and the ways a format rounds it.

/// Zero or a positive number: `0.d1d2d3… × 10^point`, with no zero at either end of the digits. Zero has none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Decimal {
    digits: Vec<u8>,
    point: i64,
}

impl Decimal {
    /// The number `text` writes in digits, with a point or an exponent if it likes. `None` for anything else.
    pub(super) fn parse(text: &[u8]) -> Option<Decimal> {
        let (number, exponent) = match text.iter().position(|c| matches!(c, b'e' | b'E')) {
            Some(at) => (&text[..at], exponent(&text[at + 1..])?),
            None => (text, 0),
        };
        let whole = number.iter().position(|c| *c == b'.').unwrap_or(number.len());
        let mut digits = Vec::with_capacity(number.len());
        for (at, c) in number.iter().enumerate() {
            if c.is_ascii_digit() {
                digits.push(c - b'0');
            } else if at != whole {
                return None;
            }
        }
        if digits.is_empty() {
            return None;
        }
        let zeros = digits.iter().take_while(|digit| **digit == 0).count();
        digits.drain(..zeros);
        let mut number = Decimal { digits, point: whole as i64 - zeros as i64 + exponent };
        number.trim();
        Some(number)
    }

    fn trim(&mut self) {
        while self.digits.last() == Some(&0) {
            self.digits.pop();
        }
        if self.digits.is_empty() {
            self.point = 0;
        }
    }

    pub(super) fn is_zero(&self) -> bool {
        self.digits.is_empty()
    }

    /// The exponent of the first digit: 0 for 1 to 9, -1 for 0.1. Zero has the one of its only digit.
    pub(super) fn magnitude(&self) -> i64 {
        if self.is_zero() {
            0
        } else {
            self.point - 1
        }
    }

    /// Times `10^by`.
    pub(super) fn shift(&mut self, by: i64) {
        if !self.is_zero() {
            self.point += by;
        }
    }

    /// Every allowed increment is 1, 2, 5 or 25 times a power of ten. Its reciprocal
    /// terminates, so scale the digits in place and apply the ordinary signed rounding
    /// to the quotient. Half-even uses the parity of the quotient, not the amount.
    pub(super) fn round_increment(&mut self, mut step: u32, places: u32, mode: &str, negative: bool) {
        if self.is_zero() {
            return;
        }
        let mut shift = i64::from(places);
        while step >= 10 && step % 10 == 0 {
            step /= 10;
            shift -= 1;
        }
        let (factor, exponent) = match step {
            2 => (5, 1),
            5 => (2, 1),
            25 => (4, 2),
            _ => (1, 0),
        };
        self.multiply(factor);
        self.shift(shift - exponent);
        self.round(0, mode, negative);
        self.multiply(step as u16);
        self.shift(-shift);
    }

    /// A factor of at most 25 can add at most two leading digits.
    fn multiply(&mut self, factor: u16) {
        if factor == 1 || self.is_zero() {
            return;
        }
        let mut carry = 0;
        for digit in self.digits.iter_mut().rev() {
            let product = u16::from(*digit) * factor + carry;
            *digit = (product % 10) as u8;
            carry = product / 10;
        }
        while carry != 0 {
            self.digits.insert(0, (carry % 10) as u8);
            carry /= 10;
            self.point += 1;
        }
        self.trim();
    }

    /// ICU relative time uses three places and rounds a tie to the even digit.
    pub(super) fn round_time(&mut self) {
        self.round(-3, "halfEven", false);
    }

    /// Normalized digits have no trailing zeros, so a digit past the point is significant.
    pub(super) fn is_integer(&self) -> bool {
        self.point >= self.digits.len() as i64
    }

    /// Last two decimal digits for ordinal selection, including implicit zeros.
    pub(super) fn integer_suffix(&self) -> Option<u8> {
        if !self.is_integer() {
            return None;
        }
        let digit = |place: i64| self.digits.get((self.point - place) as usize).copied().unwrap_or(0);
        Some(10 * digit(2) + digit(1))
    }

    pub(super) fn is_one(&self) -> bool {
        self.point == 1 && self.digits == [1]
    }

    /// The digits store the magnitude. Directed modes also need the original sign.
    pub(super) fn round(&mut self, last: i64, mode: &str, negative: bool) {
        if self.is_zero() {
            return;
        }
        let away = match mode {
            "ceil" => !negative,
            "floor" => negative,
            "expand" => true,
            _ => false,
        };
        let Ok(keep) = usize::try_from(self.point - last) else {
            // Even the first discarded place is zero. Reuse the digit buffer.
            self.digits.clear();
            if away {
                self.digits.push(1);
                self.point = last + 1;
            } else {
                self.point = 0;
            }
            return;
        };
        let Some(&next) = self.digits.get(keep) else { return };
        let up = match mode {
            "ceil" | "floor" | "expand" | "trunc" => away,
            _ if next != 5 || self.digits.len() > keep + 1 => next >= 5,
            "halfCeil" => !negative,
            "halfFloor" => negative,
            "halfTrunc" => false,
            "halfEven" => keep > 0 && self.digits[keep - 1] % 2 != 0,
            _ => true,
        };
        self.digits.truncate(keep);
        if up {
            while self.digits.last() == Some(&9) {
                self.digits.pop();
            }
            match self.digits.last_mut() {
                Some(digit) => *digit += 1,
                None => {
                    self.digits.push(1);
                    self.point += 1;
                }
            }
        }
        self.trim();
    }

    /// The digits before the point, at least `least` of them, and those after it, at least `least_after`.
    pub(super) fn text(&self, least: usize, least_after: usize) -> (String, String) {
        let digit =
            |at: i64| usize::try_from(at).ok().and_then(|at| self.digits.get(at)).map_or('0', |d| char::from(b'0' + d));
        let before = self.point.max(least as i64);
        let after = (self.digits.len() as i64 - self.point).max(least_after as i64);
        ((self.point - before..self.point).map(digit).collect(), (self.point..self.point + after).map(digit).collect())
    }
}

/// The number after an `e`. One too long to read is as good as any other that is out of reach.
pub(super) fn exponent(text: &[u8]) -> Option<i64> {
    let (sign, digits) = match text {
        [b'-', digits @ ..] => (-1, digits),
        [b'+', digits @ ..] | digits => (1, digits),
    };
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(sign * digits.iter().fold(0, |all: i64, digit| (all * 10 + i64::from(digit - b'0')).min(1 << 40)))
}

#[cfg(test)]
mod tests {
    use super::Decimal;

    fn rounded(text: &str, last: i64) -> (String, String) {
        let mut number = Decimal::parse(text.as_bytes()).unwrap();
        number.round(last, "halfExpand", false);
        number.text(1, 0)
    }

    fn is(text: (String, String), whole: &str, fraction: &str) {
        assert_eq!((text.0.as_str(), text.1.as_str()), (whole, fraction));
    }

    #[test]
    fn digits_are_read_and_written() {
        is(rounded("00120.0500", -9), "120", "05");
        is(rounded("1.5e-3", -9), "0", "0015");
        is(rounded("12E+3", -9), "12000", "");
        is(rounded(".5", -9), "0", "5");
        is(rounded("0e99999999999999999999", -9), "0", "");
        for text in ["", ".", "1.2.3", "0x1F", "1e", "1e+", "-1", "1 "] {
            assert_eq!(Decimal::parse(text.as_bytes()), None, "{text}");
        }
        assert_eq!(Decimal::parse(b"7").unwrap().text(3, 2), ("007".to_owned(), "00".to_owned()));
    }

    #[test]
    fn a_half_goes_up() {
        is(rounded("2.5", 0), "3", "");
        is(rounded("2.4999", 0), "2", "");
        is(rounded("0.5", 0), "1", "");
        is(rounded("0.05", 0), "0", "");
        is(rounded("999.95", -1), "1000", "");
        is(rounded("199", 1), "200", "");
        is(rounded("4", 1), "0", "");
        is(rounded("5", 1), "10", "");
        is(rounded("5", 3), "0", "");
    }
}
