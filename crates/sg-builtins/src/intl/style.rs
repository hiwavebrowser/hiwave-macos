//! Currencies and units in English: how each is written, as Chrome writes it.
use super::{invalid, Options};
use std::borrow::Cow;
use crate::message::{tell, Part};
use sg_vm::{ErrorKind, Halt, Local, Scope, Store};

/// What the numbers of a format are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Style {
    Decimal,
    Percent,
    /// `display` is a place in [`CURRENCY_DISPLAYS`]. With `accounting` a negative amount stands in parentheses.
    Currency { code: [u8; 3], display: usize, accounting: bool },
    /// Places in [`UNITS`] and [`UNIT_DISPLAYS`].
    Unit { unit: usize, display: usize },
}

pub(super) const CURRENCY_DISPLAYS: [&str; 4] = ["symbol", "code", "narrowSymbol", "name"];
const CODE: usize = 1;
const NARROW_SYMBOL: usize = 2;
pub(super) const CURRENCY_NAME: usize = 3;
pub(super) const CURRENCY_SIGNS: [&str; 2] = ["standard", "accounting"];
pub(super) const UNIT_DISPLAYS: [&str; 3] = ["short", "narrow", "long"];
const NARROW: usize = 1;
const LONG: usize = 2;

impl Style {
    /// The options that say what the numbers are, read in Chrome's order.
    pub(super) fn read<S: Store>(cx: &Scope<'_, S>, options: &Options<'_, '_, S>) -> Result<Style, Halt> {
        let style = options.one_of("style", &["decimal", "percent", "currency", "unit"])?;
        let currency = options.get("currency")?;
        let code = if !cx.is_undefined(currency) {
            currency_code(cx, currency)?
        } else if style == 2 {
            return Err(cx.type_error("Currency code is required with currency style."));
        } else {
            [0; 3]
        };
        let display = options.one_of("currencyDisplay", &CURRENCY_DISPLAYS)?;
        let accounting = options.one_of("currencySign", &CURRENCY_SIGNS)? == 1;
        let unit = options.get("unit")?;
        let unit = if !cx.is_undefined(unit) {
            unit_of(cx, unit, options.asker)?
        } else if style == 3 {
            return Err(cx.type_error(&format!("Invalid unit argument for {}() ''", options.asker)));
        } else {
            0
        };
        let unit_display = options.one_of("unitDisplay", &UNIT_DISPLAYS)?;
        match style {
            0 => Ok(Style::Decimal),
            1 => Ok(Style::Percent),
            2 => Ok(Style::Currency { code, display, accounting }),
            _ => Ok(Style::Unit { unit, display: unit_display }),
        }
    }

    /// All of it in one number that is not negative.
    pub(super) fn packed(self) -> i32 {
        match self {
            Style::Decimal => 0,
            Style::Percent => 1,
            Style::Currency { code, display, accounting } => {
                let letters = code.iter().fold(0, |all, c| all << 5 | i32::from(c - b'A'));
                letters << 5 | (display as i32) << 3 | i32::from(accounting) << 2 | 2
            }
            Style::Unit { unit, display } => (unit as i32) << 5 | (display as i32) << 3 | 3,
        }
    }

    pub(super) fn unpacked(packed: i32) -> Style {
        let display = (packed >> 3 & 3) as usize;
        match packed & 3 {
            0 => Style::Decimal,
            1 => Style::Percent,
            2 => {
                let code = [15, 10, 5].map(|at| b'A' + (packed >> at & 31) as u8);
                Style::Currency { code, display, accounting: packed >> 2 & 1 == 1 }
            }
            _ => Style::Unit { unit: (packed >> 5) as usize, display },
        }
    }
}

/// Checked whatever the style is.
fn currency_code<S: Store>(cx: &Scope<'_, S>, value: Local) -> Result<[u8; 3], Halt> {
    let units = cx.to_units(value)?;
    let mut code = [0; 3];
    if units.len() == 3 && units.iter().all(|unit| u8::try_from(*unit).is_ok_and(|c| c.is_ascii_alphabetic())) {
        for (letter, unit) in code.iter_mut().zip(units) {
            *letter = (unit as u8).to_ascii_uppercase();
        }
        Ok(code)
    } else {
        Err(invalid(cx, "Invalid currency code : ", &units))
    }
}

/// Index the numerator in the first row and each denominator in a subsequent row.
/// All 45 + 45² possibilities fit the existing packed style.
fn unit_of<S: Store>(cx: &Scope<'_, S>, value: Local, asker: &str) -> Result<usize, Halt> {
    let units = cx.to_units(value)?;
    let text = String::from_utf16_lossy(&units);
    let place = |name: &str| UNITS.iter().position(|unit| unit.0 == name);
    if let Some(unit) = place(&text) {
        return Ok(unit);
    }
    if let Some((a, b)) = text.split_once("-per-").and_then(|(a, b)| place(a).zip(place(b))) {
        return Ok(a + UNITS.len() * (b + 1));
    }
    if units.contains(&0) || String::from_utf16(&units).is_err() {
        return Err(Halt::Unsupported("the message for such a text"));
    }
    let before = format!("Invalid unit argument for {asker}() '");
    Err(tell(cx, ErrorKind::Range, &[Part::Text(&before), Part::Units(&units), Part::Text("'")]))
}

/// How a currency is written with a number.
pub(super) fn symbol(code: &[u8; 3], display: usize) -> &str {
    let find = |list: &[(&str, &'static str)]| list.iter().find(|entry| entry.0.as_bytes() == code).map(|entry| entry.1);
    match display {
        CODE => None,
        NARROW_SYMBOL => find(&NARROW_SYMBOLS).or_else(|| find(&SYMBOLS)),
        _ => find(&SYMBOLS),
    }
    .unwrap_or_else(|| std::str::from_utf8(code).expect("currency codes are ASCII"))
}

/// How many digits after the point a currency has.
pub(super) fn digits_of(code: &[u8; 3]) -> u32 {
    let is_in = |list: &[&str]| list.iter().any(|name| name.as_bytes() == code);
    if is_in(&NO_DIGITS) {
        0
    } else if is_in(&THREE_DIGITS) {
        3
    } else if is_in(&FOUR_DIGITS) {
        4
    } else {
        2
    }
}

/// How a unit is written after a number, with a space where there is one. `one` as in `1 day`.
fn simple(unit: usize, display: usize, one: bool) -> &'static str {
    let (_, short, narrow, long) = &UNITS[unit];
    let forms = match display {
        NARROW => return narrow,
        LONG => long,
        _ => short,
    };
    forms[usize::from(!one)]
}

/// The currencies that have a symbol; the others are written by their code.
const SYMBOLS: [(&str, &str); 21] = [
    ("AUD", "A$"), ("BRL", "R$"), ("CAD", "CA$"), ("CNY", "CN¥"), ("EUR", "€"), ("GBP", "£"), ("HKD", "HK$"),
    ("ILS", "₪"), ("INR", "₹"), ("JPY", "¥"), ("KRW", "₩"), ("MXN", "MX$"), ("NZD", "NZ$"), ("PHP", "₱"),
    ("TWD", "NT$"), ("USD", "$"), ("VND", "₫"), ("XAF", "FCFA"), ("XCD", "EC$"), ("XOF", "F\u{202F}CFA"),
    ("XPF", "CFPF"),
];

/// The currencies whose narrow symbol is another.
const NARROW_SYMBOLS: [(&str, &str); 87] = [
    ("AFN", "؋"), ("AMD", "֏"), ("AOA", "Kz"), ("ARS", "$"), ("AUD", "$"), ("AZN", "₼"), ("BAM", "KM"), ("BBD", "$"),
    ("BDT", "৳"), ("BMD", "$"), ("BND", "$"), ("BOB", "Bs"), ("BSD", "$"), ("BWP", "P"), ("BZD", "$"), ("CAD", "$"),
    ("CLP", "$"), ("CNY", "¥"), ("COP", "$"), ("CRC", "₡"), ("CUC", "$"), ("CUP", "$"), ("CZK", "Kč"), ("DKK", "kr"),
    ("DOP", "$"), ("EGP", "E£"), ("FJD", "$"), ("FKP", "£"), ("GEL", "₾"), ("GHS", "GH₵"), ("GIP", "£"),
    ("GNF", "FG"), ("GTQ", "Q"), ("GYD", "$"), ("HKD", "$"), ("HNL", "L"), ("HRK", "kn"), ("HUF", "Ft"),
    ("IDR", "Rp"), ("ISK", "kr"), ("JMD", "$"), ("KGS", "⃀"), ("KHR", "៛"), ("KMF", "CF"), ("KPW", "₩"), ("KYD", "$"),
    ("KZT", "₸"), ("LAK", "₭"), ("LBP", "L£"), ("LKR", "Rs"), ("LRD", "$"), ("MGA", "Ar"), ("MMK", "K"), ("MNT", "₮"),
    ("MUR", "Rs"), ("MXN", "$"), ("MYR", "RM"), ("NAD", "$"), ("NGN", "₦"), ("NIO", "C$"), ("NOK", "kr"),
    ("NPR", "Rs"), ("NZD", "$"), ("PKR", "Rs"), ("PLN", "zł"), ("PYG", "₲"), ("RON", "lei"), ("RUB", "₽"),
    ("RWF", "RF"), ("SBD", "$"), ("SEK", "kr"), ("SGD", "$"), ("SHP", "£"), ("SRD", "$"), ("SSP", "£"), ("STN", "Db"),
    ("SYP", "£"), ("THB", "฿"), ("TOP", "T$"), ("TRY", "₺"), ("TTD", "$"), ("TWD", "$"), ("UAH", "₴"), ("UYU", "$"),
    ("XCD", "$"), ("ZAR", "R"), ("ZMW", "ZK"),
];

const NO_DIGITS: [&str; 47] = [
    "ADP", "AFN", "ALL", "BIF", "BYR", "CLP", "COP", "DJF", "ESP", "GNF", "HUF", "IDR", "IQD", "IRR", "ISK", "ITL",
    "JPY", "KMF", "KPW", "KRW", "LAK", "LBP", "LUF", "MGA", "MGF", "MMK", "MRO", "PKR", "PYG", "RSD", "RWF", "SLL",
    "SOS", "STD", "SYP", "TMM", "TRL", "UGX", "UYI", "VND", "VUV", "XAF", "XOF", "XPF", "YER", "ZMK", "ZWD",
];
const THREE_DIGITS: [&str; 6] = ["BHD", "JOD", "KWD", "LYD", "OMR", "TND"];
const FOUR_DIGITS: [&str; 2] = ["CLF", "UYW"];

/// The name of a unit in options, and how it is written: short for one and for more, narrow, and long for one and for
/// more.
type Unit = (&'static str, [&'static str; 2], &'static str, [&'static str; 2]);

const UNITS: [Unit; 45] = [
    ("acre", [" ac", " ac"], "ac", [" acre", " acres"]),
    ("bit", [" bit", " bit"], "bit", [" bit", " bits"]),
    ("byte", [" byte", " byte"], "B", [" byte", " bytes"]),
    ("celsius", ["°C", "°C"], "°C", [" degree Celsius", " degrees Celsius"]),
    ("centimeter", [" cm", " cm"], "cm", [" centimeter", " centimeters"]),
    ("day", [" day", " days"], "d", [" day", " days"]),
    ("degree", [" deg", " deg"], "°", [" degree", " degrees"]),
    ("fahrenheit", ["°F", "°F"], "°", [" degree Fahrenheit", " degrees Fahrenheit"]),
    ("fluid-ounce", [" fl oz", " fl oz"], "fl oz", [" fluid ounce", " fluid ounces"]),
    ("foot", [" ft", " ft"], "′", [" foot", " feet"]),
    ("gallon", [" gal", " gal"], "gal", [" gallon", " gallons"]),
    ("gigabit", [" Gb", " Gb"], "Gb", [" gigabit", " gigabits"]),
    ("gigabyte", [" GB", " GB"], "GB", [" gigabyte", " gigabytes"]),
    ("gram", [" g", " g"], "g", [" gram", " grams"]),
    ("hectare", [" ha", " ha"], "ha", [" hectare", " hectares"]),
    ("hour", [" hr", " hr"], "h", [" hour", " hours"]),
    ("inch", [" in", " in"], "″", [" inch", " inches"]),
    ("kilobit", [" kb", " kb"], "kb", [" kilobit", " kilobits"]),
    ("kilobyte", [" kB", " kB"], "kB", [" kilobyte", " kilobytes"]),
    ("kilogram", [" kg", " kg"], "kg", [" kilogram", " kilograms"]),
    ("kilometer", [" km", " km"], "km", [" kilometer", " kilometers"]),
    ("liter", [" L", " L"], "L", [" liter", " liters"]),
    ("megabit", [" Mb", " Mb"], "Mb", [" megabit", " megabits"]),
    ("megabyte", [" MB", " MB"], "MB", [" megabyte", " megabytes"]),
    ("meter", [" m", " m"], "m", [" meter", " meters"]),
    ("microsecond", [" μs", " μs"], "μs", [" microsecond", " microseconds"]),
    ("mile", [" mi", " mi"], "mi", [" mile", " miles"]),
    ("mile-scandinavian", [" smi", " smi"], "smi", [" mile-scandinavian", " miles-scandinavian"]),
    ("milliliter", [" mL", " mL"], "mL", [" milliliter", " milliliters"]),
    ("millimeter", [" mm", " mm"], "mm", [" millimeter", " millimeters"]),
    ("millisecond", [" ms", " ms"], "ms", [" millisecond", " milliseconds"]),
    ("minute", [" min", " min"], "m", [" minute", " minutes"]),
    ("month", [" mth", " mths"], "m", [" month", " months"]),
    ("nanosecond", [" ns", " ns"], "ns", [" nanosecond", " nanoseconds"]),
    ("ounce", [" oz", " oz"], "oz", [" ounce", " ounces"]),
    ("percent", ["%", "%"], "%", [" percent", " percent"]),
    ("petabyte", [" PB", " PB"], "PB", [" petabyte", " petabytes"]),
    ("pound", [" lb", " lb"], "#", [" pound", " pounds"]),
    ("second", [" sec", " sec"], "s", [" second", " seconds"]),
    ("stone", [" st", " st"], "st", [" stone", " stones"]),
    ("terabit", [" Tb", " Tb"], "Tb", [" terabit", " terabits"]),
    ("terabyte", [" TB", " TB"], "TB", [" terabyte", " terabytes"]),
    ("week", [" wk", " wks"], "w", [" week", " weeks"]),
    ("yard", [" yd", " yd"], "yd", [" yard", " yards"]),
    ("year", [" yr", " yrs"], "y", [" year", " years"]),
];

pub(super) fn units() -> impl Iterator<Item = &'static str> {
    UNITS.iter().map(|entry| entry.0)
}

fn split(unit: usize) -> (usize, Option<usize>) {
    (unit % UNITS.len(), (unit / UNITS.len()).checked_sub(1))
}

pub(super) fn unit_name(unit: usize) -> Cow<'static, str> {
    let (a, b) = split(unit);
    match b {
        None => Cow::Borrowed(UNITS[a].0),
        Some(b) => Cow::Owned(format!("{}-per-{}", UNITS[a].0, UNITS[b].0)),
    }
}

pub(super) fn unit_text(unit: usize, display: usize, one: bool) -> Cow<'static, str> {
    let (a, b) = split(unit);
    let label = simple(a, display, one);
    let Some(b) = b else { return Cow::Borrowed(label) };
    if display == LONG {
        return Cow::Owned(format!("{label} per {}", simple(b, LONG, true).trim_start()));
    }
    let denominator = UNITS[b].0;
    match (UNITS[a].0, denominator) {
        ("percent", _) => return Cow::Borrowed("%"),
        ("mile", "hour") => return Cow::Borrowed(if display == NARROW { "mph" } else { " mph" }),
        ("mile", "gallon") => return Cow::Borrowed(if display == NARROW { "mpg" } else { " mpg" }),
        _ => {}
    }
    let per = match (display, denominator) {
        (0, "gallon") => "gal US",
        (0, "month") => "m",
        (0, "day" | "hour" | "second" | "week" | "year") => simple(b, NARROW, true),
        (NARROW, "foot" | "inch" | "minute" | "pound") => simple(b, 0, true),
        _ => simple(b, display, true),
    };
    Cow::Owned(format!("{label}/{}", per.trim_start()))
}

#[cfg(test)]
mod tests {
    use super::{Style, UNITS};

    #[test]
    fn a_style_fits_one_number() {
        let currency = |code: &[u8; 3], display, accounting| Style::Currency { code: *code, display, accounting };
        let last = Style::Unit { unit: UNITS.len() * (UNITS.len() + 1) - 1, display: 2 };
        for style in [Style::Decimal, Style::Percent, currency(b"AZQ", 2, true), currency(b"ZAZ", 3, false), last] {
            assert!(style.packed() >= 0);
            assert_eq!(Style::unpacked(style.packed()), style);
        }
    }
}
