//! `Intl.NumberFormat` in English, and what `toLocaleString` of numbers does with it.
//!
//! Built: every style and notation, digits, grouping and signs. Other rounding modes stop the program.
mod range;
use super::currency_names;
use super::decimal::{exponent, Decimal};
use super::style::{digits_of, symbol, unit_name, unit_text, Style, CURRENCY_DISPLAYS, CURRENCY_NAME, CURRENCY_SIGNS, UNIT_DISPLAYS};
use super::{invalid, locale, supported_locales_of, within, Options, ENGLISH};
use crate::iterator::wrong_receiver;
use crate::string::text::{length, work};
use crate::{built, create_from, kept, link, members, Out};
use sg_vm::{
    is_space, names, string_to_number, with_number_text, Args, Attrs, Class, Halt, Hint, Key, Kind, Local, Scope, Store,
};

const PROTO: usize = kept::NUMBER;
/// Two slots: settings including style, and the bound function once requested.
const SETTINGS: u8 = 0;
const BOUND: u8 = 1;
const SLOTS: u8 = 2;

pub(super) fn install<S: Store>(cx: &Scope<'_, S>, intl: Local) -> Result<(), Halt> {
    let cx = cx.child();
    let proto = cx.object()?;
    cx.keep(PROTO, proto);
    let maker = cx.constructor("NumberFormat", 0, construct::<S>)?;
    cx.define(maker, names::PROTOTYPE, proto, Attrs::NONE)?;
    members(&cx, maker, &[built("supportedLocalesOf", 1, supported::<S>)])?;
    cx.define(intl, cx.key("NumberFormat")?, maker, Attrs::HIDDEN)?;
    link(&cx, proto, maker)?;
    members(
        &cx,
        proto,
        &[built("resolvedOptions", 0, resolved_options::<S>), built("formatToParts", 1, format_to_parts::<S>)],
    )?;
    cx.define_accessor(
        proto,
        cx.key("format")?,
        cx.function("get format", 0, format::<S>)?,
        cx.undefined(),
        Attrs::CONFIGURABLE,
    )?;
    members(&cx, proto, &[
        built("formatRange", 2, range::format::<S, false>),
        built("formatRangeToParts", 2, range::format::<S, true>),
    ])?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("Intl.NumberFormat")?, Attrs::CONFIGURABLE)
}

/// How to round, and how many digits to show at least.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Digits {
    /// After the point.
    Fraction { least: u32, most: u32 },
    /// From the first that is not zero.
    Significant { least: u32, most: u32 },
    /// Whole numbers, but two digits of a number that has fewer before the point.
    Short,
    /// Equal minimum and maximum fraction digits, plus the index into INCREMENTS.
    Increment { places: u32, index: u32 },
}

impl Digits {
    pub(super) fn increment(self) -> u32 {
        match self {
            Digits::Increment { index, .. } => INCREMENTS[index as usize],
            _ => 1,
        }
    }
}

/// What a format was told. The numbers are places in the lists below, which are in the order of [`Options::one_of`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Settings {
    pub(super) locale: usize,
    style: Style,
    pub(super) notation: usize,
    grouping: usize,
    sign: usize,
    /// The least number of digits before the point.
    pub(super) whole: u32,
    pub(super) digits: Digits,
    pub(super) rounding: usize,
    pub(super) strip: bool,
}

pub(super) const NOTATIONS: [&str; 4] = ["standard", "compact", "scientific", "engineering"];
pub(super) const COMPACT: usize = 1;
const SCIENTIFIC: usize = 2;
const ENGINEERING: usize = 3;
/// The compact notation in words.
pub(super) const COMPACT_LONG: usize = 4;
const GROUPINGS: [&str; 3] = ["auto", "always", "min2"];
const ALWAYS_GROUPED: usize = 1;
const TWO_BEFORE_A_GROUP: usize = 2;
const NOT_GROUPED: usize = 3;
const SIGNS: [&str; 5] = ["auto", "never", "always", "exceptZero", "negative"];
pub(super) const ROUNDINGS: [&str; 9] =
    ["halfExpand", "ceil", "floor", "expand", "trunc", "halfCeil", "halfFloor", "halfTrunc", "halfEven"];
const INCREMENTS: [u32; 15] = [1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 2500, 5000];

/// The bits [`Settings::packed`] gives each of its numbers.
const WIDTHS: [u32; 6] = [1, 5, 2, 8, 14, 1];

impl Settings {
    pub(super) const fn plain(locale: usize) -> Settings {
        Settings {
            locale,
            style: Style::Decimal,
            notation: 0,
            grouping: 0,
            sign: 0,
            rounding: 0,
            strip: false,
            whole: 1,
            digits: Digits::Fraction { least: 0, most: 3 },
        }
    }

    /// The options, read in Chrome's order.
    fn read<S: Store>(cx: &Scope<'_, S>, locale: usize, options: &Options<'_, '_, S>) -> Result<Settings, Halt> {
        options.one_of("localeMatcher", &["best fit", "lookup"])?;
        numbering_system(cx, options.get("numberingSystem")?)?;
        let style = Style::read(cx, options)?;
        let mut notation = options.one_of("notation", &NOTATIONS)?;
        let whole = options.number("minimumIntegerDigits", 1, 21)?.unwrap_or(1);
        let mut rounding = 0;
        let mut strip = false;
        let digits = read_digits(cx, options, style, notation, &mut rounding, &mut strip)?;
        let long = options.one_of("compactDisplay", &["short", "long"])? == 1;
        let grouping = grouping(cx, options)?.unwrap_or(if notation == COMPACT { TWO_BEFORE_A_GROUP } else { 0 });
        let sign = options.one_of("signDisplay", &SIGNS)?;
        if notation == COMPACT && long {
            notation = COMPACT_LONG;
        }
        Ok(Settings { locale, style, notation, grouping, sign, whole, digits, rounding, strip })
    }

    /// The 31 shared settings bits and 20 style bits fit exactly in a single JS number.
    /// PluralRules uses only the low bits and keeps its existing integer representation.
    fn format_bits(&self) -> f64 {
        let bits = (self.style.packed() as u64) << 31 | self.packed() as u64;
        debug_assert!(bits < 1 << 51);
        bits as f64
    }

    fn from_format_bits(value: f64) -> Settings {
        let bits = value as u64;
        let mut settings = Settings::unpacked((bits & ((1 << 31) - 1)) as i32);
        settings.style = Style::unpacked((bits >> 31) as i32);
        settings
    }

    /// All of it but the style in one number that is not negative.
    pub(super) fn packed(&self) -> i32 {
        // 101² fraction pairs and 22² significant pairs leave room for compact and 15 × 101 increments in 14 bits.
        let digits = match self.digits {
            Digits::Fraction { least, most } => least * 101 + most,
            Digits::Significant { least, most } => 10201 + least * 22 + most,
            Digits::Short => 10685,
            Digits::Increment { places, index } => 10686 + index * 101 + places,
        };
        let parts = [
            self.locale as u32,
            (self.notation * 5 + self.sign) as u32,
            self.grouping as u32,
            self.whole * 9 + self.rounding as u32,
            digits,
            self.strip as u32,
        ];
        parts.iter().zip(WIDTHS).fold(0, |all, (part, width)| all << width | part) as i32
    }

    pub(super) fn unpacked(packed: i32) -> Settings {
        let mut rest = packed as u32;
        let mut parts = [0; WIDTHS.len()];
        for (part, width) in parts.iter_mut().zip(WIDTHS).rev() {
            *part = rest & ((1 << width) - 1);
            rest >>= width;
        }
        let [locale, format, grouping, precision, pair, strip] = parts;
        let digits = match pair {
            0..=10200 => Digits::Fraction { least: pair / 101, most: pair % 101 },
            10201..=10684 => Digits::Significant { least: (pair - 10201) / 22, most: (pair - 10201) % 22 },
            10686..=12200 => Digits::Increment { places: (pair - 10686) % 101, index: (pair - 10686) / 101 },
            _ => Digits::Short,
        };
        Settings {
            locale: locale as usize,
            style: Style::Decimal,
            notation: (format / 5) as usize,
            grouping: grouping as usize,
            sign: (format % 5) as usize,
            whole: precision / 9,
            rounding: (precision % 9) as usize,
            strip: strip != 0,
            digits,
        }
    }
}

/// Only the digits 0 to 9 are built; what cannot be the name of a set of digits is an error.
pub(super) fn numbering_system<S: Store>(cx: &Scope<'_, S>, value: Local) -> Result<(), Halt> {
    if cx.is_undefined(value) {
        return Ok(());
    }
    let units = cx.to_units(value)?;
    let letter = |unit: &u16| u8::try_from(*unit).is_ok_and(|c| c.is_ascii_alphanumeric());
    if units
        .split(|unit| *unit == u16::from(b'-'))
        .any(|part| !(3..=8).contains(&part.len()) || !part.iter().all(letter))
    {
        return Err(invalid(cx, "Invalid numberingSystem : ", &units));
    }
    if "latn".encode_utf16().eq(units) {
        Ok(())
    } else {
        Err(Halt::Unsupported("digits other than 0 to 9"))
    }
}

/// `SetNumberFormatDigitOptions`. The numbers of digits are read before the ways of rounding and converted after them.
pub(super) fn read_digits<S: Store>(
    cx: &Scope<'_, S>,
    options: &Options<'_, '_, S>,
    style: Style,
    notation: usize,
    rounding: &mut usize,
    strip: &mut bool,
) -> Result<Digits, Halt> {
    const FRACTION: [&str; 2] = ["minimumFractionDigits", "maximumFractionDigits"];
    const SIGNIFICANT: [&str; 2] = ["minimumSignificantDigits", "maximumSignificantDigits"];
    let fraction = [options.get(FRACTION[0])?, options.get(FRACTION[1])?];
    let significant = [options.get(SIGNIFICANT[0])?, options.get(SIGNIFICANT[1])?];
    let increment = options.number("roundingIncrement", 1, 5000)?.unwrap_or(1);
    let Some(index) = INCREMENTS.iter().position(|&value| value == increment) else {
        return Err(cx.range_error("roundingIncrement value is out of range."));
    };
    *rounding = options.one_of("roundingMode", &ROUNDINGS)?;
    let otherwise = options.one_of("roundingPriority", &["auto", "morePrecision", "lessPrecision"])?;
    *strip = options.one_of("trailingZeroDisplay", &["auto", "stripIfInteger"])? != 0;
    let incompatible = || cx.type_error("RoundingType is not fractionDigits");
    if otherwise != 0 && increment != 1 {
        return Err(incompatible());
    }
    if otherwise != 0 {
        return Err(Halt::Unsupported("a number rounded in another way than usual"));
    }
    let given = |pair: [Local; 2]| pair.iter().any(|value| !cx.is_undefined(*value));
    if given(significant) {
        let least = within(cx, SIGNIFICANT[0], significant[0], 1, 21)?.unwrap_or(1);
        let most = within(cx, SIGNIFICANT[1], significant[1], least, 21)?.unwrap_or(21);
        return if increment == 1 { Ok(Digits::Significant { least, most }) } else { Err(incompatible()) };
    }
    if notation == COMPACT && !given(fraction) {
        return if increment == 1 { Ok(Digits::Short) } else { Err(incompatible()) };
    }
    let (usual_least, usual) = match style {
        Style::Percent => (0, 0),
        Style::Currency { code, .. } if notation == 0 => {
            let digits = digits_of(&code);
            (digits, digits)
        }
        _ => (0, 3),
    };
    let least = within(cx, FRACTION[0], fraction[0], 0, 100)?;
    let most = within(cx, FRACTION[1], fraction[1], 0, 100)?;
    let most = most.unwrap_or(usual.max(least.unwrap_or(0)));
    let least = least.unwrap_or(usual_least.min(most));
    if least > most || (increment != 1 && least != most) {
        return Err(cx.range_error("maximumFractionDigits value is out of range."));
    }
    if increment == 1 {
        Ok(Digits::Fraction { least, most })
    } else {
        Ok(Digits::Increment { places: least, index: index as u32 })
    }
}

/// `useGrouping`, which takes `true` and `false` besides its texts. `None` where the notation decides.
fn grouping<S: Store>(cx: &Scope<'_, S>, options: &Options<'_, '_, S>) -> Result<Option<usize>, Halt> {
    const NAME: &str = "useGrouping";
    let value = options.get(NAME)?;
    if cx.is_undefined(value) {
        return Ok(None);
    }
    if !cx.to_boolean(value) {
        return Ok(Some(NOT_GROUPED));
    }
    if cx.kind(value) == Kind::Bool {
        return Ok(Some(ALWAYS_GROUPED));
    }
    let [auto, always, min2] = GROUPINGS;
    // The texts `true` and `false` both leave it to the notation.
    let place = options.place(NAME, value, &[auto, always, min2, "true", "false"])?;
    Ok((place < GROUPINGS.len()).then_some(place))
}

/// A number to be written: whether a minus sign goes with it, which it does with negative zero, and how large it is.
pub(super) struct Number {
    pub(super) negative: bool,
    pub(super) size: Size,
}

pub(super) enum Size {
    NotANumber,
    Infinite,
    Finite(Decimal),
}

const UNREADABLE: Halt = Halt::Unsupported("a number whose digits cannot be read");

impl Number {
    pub(super) fn from_f64(x: f64) -> Result<Number, Halt> {
        let size = if x.is_nan() {
            Size::NotANumber
        } else if x.is_infinite() {
            Size::Infinite
        } else {
            Size::Finite(with_number_text(x.abs(), Decimal::parse).ok_or(UNREADABLE)?)
        };
        Ok(Number { negative: x.is_sign_negative() && !x.is_nan(), size })
    }

    /// `ToIntlMathematicalValue`: a BigInt and the digits of a text keep every digit.
    fn of<S: Store>(cx: &Scope<'_, S>, value: Local) -> Result<Number, Halt> {
        let scope = cx.child();
        let value = scope.to_primitive(value, Hint::Number)?;
        if !matches!(scope.kind(value), Kind::BigInt | Kind::String) {
            return Number::from_f64(scope.to_number(value)?);
        }
        let text = scope.to_string(value)?;
        scope.charge(work(length(&scope, text)))?;
        let units = scope.units(text);
        let bigint = scope.kind(value) == Kind::BigInt;
        // How large a double is decides whether a text is a number, and which are infinite.
        let near = if bigint { 0.0 } else { string_to_number(&units) };
        let text = String::from_utf16_lossy(&units);
        let text = text.trim_matches(is_space);
        let digits = Decimal::parse(text.trim_start_matches(['-', '+']).as_bytes());
        match digits {
            Some(digits) if near.is_finite() => {
                if digits.magnitude() < -1000 {
                    return Err(Halt::Unsupported("a number this close to zero"));
                }
                // Zero with a very large exponent is an error in Chrome.
                let after_e = text.split_once(['e', 'E']).and_then(|(_, after)| exponent(after.as_bytes()));
                if digits.is_zero() && after_e.is_some_and(|e| e.abs() > 1000) {
                    return Err(Halt::Unsupported("zero with such an exponent"));
                }
                Ok(Number { negative: text.starts_with('-'), size: Size::Finite(digits) })
            }
            _ => Number::from_f64(near),
        }
    }
}

impl Settings {
    pub(super) fn is_compact(&self) -> bool {
        matches!(self.notation, COMPACT | COMPACT_LONG)
    }

    /// Rounds `number`, and says how many digits it has to show after the point.
    fn round(&self, number: &mut Decimal, negative: bool) -> usize {
        let least = match self.digits {
            Digits::Fraction { least, most } => {
                number.round(-i64::from(most), ROUNDINGS[self.rounding], negative);
                i64::from(least)
            }
            Digits::Significant { least, most } => {
                number.round(number.magnitude() + 1 - i64::from(most), ROUNDINGS[self.rounding], negative);
                i64::from(least) - 1 - number.magnitude()
            }
            Digits::Increment { places, .. } => {
                number.round_increment(self.digits.increment(), places, ROUNDINGS[self.rounding], negative);
                i64::from(places)
            }
            Digits::Short => {
                number.round((number.magnitude() - 1).min(0), ROUNDINGS[self.rounding], negative);
                0
            }
        };
        if self.strip && number.is_integer() { 0 } else { usize::try_from(least).unwrap_or(0) }
    }

    /// Rounds `number`, which the compact notation counts in thousands, millions and so on: gives how many times a
    /// thousand was taken out of it, and how many digits it has to show after the point.
    pub(super) fn scale(&self, number: &mut Decimal, negative: bool) -> (i64, usize) {
        if !self.is_compact() {
            return (0, self.round(number, negative));
        }
        let most = THOUSANDS.len() as i64;
        let power = (number.magnitude() / 3).clamp(0, most);
        number.shift(-3 * power);
        let after = self.round(number, negative);
        // Rounded up to a thousand of a thing, it is one of the next: 999,999 is `1M`.
        if number.magnitude() == 3 && power < most {
            number.shift(-3);
            return (power + 1, self.round(number, negative));
        }
        (power, after)
    }

    /// Scale the significand and account for a carry across the exponent boundary.
    fn scientific(&self, number: &mut Decimal, negative: bool) -> (i64, usize) {
        let step = if self.notation == ENGINEERING { 3 } else { 1 };
        let exponent = number.magnitude().div_euclid(step) * step;
        number.shift(-exponent);
        let after = self.round(number, negative);
        if number.magnitude() == step {
            number.shift(-step);
            return (exponent + step, self.round(number, negative));
        }
        (exponent, after)
    }

    /// Emit borrowed pieces directly to the output string or the JS parts array.
    pub(super) fn write(&self, mut number: Number, mut put: impl FnMut(&'static str, &str) -> Result<(), Halt>) -> Result<(), Halt> {
        let scientific = matches!(self.notation, SCIENTIFIC | ENGINEERING);
        let (mut power, mut after) = (0, 0);
        let nothing = match &mut number.size {
            Size::NotANumber => true,
            Size::Infinite => false,
            Size::Finite(n) => {
                if self.style == Style::Percent {
                    n.shift(2);
                }
                (power, after) = if scientific { self.scientific(n, number.negative) } else { self.scale(n, number.negative) };
                n.is_zero()
            }
        };
        let show = match SIGNS[self.sign] {
            "never" => false,
            "always" => true,
            "exceptZero" => !nothing,
            "negative" => number.negative && !nothing,
            _ => number.negative,
        };
        // A name follows the number, using its ordinary sign. Only a prefix can use parentheses.
        let prefix = match &self.style {
            Style::Currency { code, display, accounting } if *display != CURRENCY_NAME => {
                Some((symbol(code, *display), *accounting))
            }
            _ => None,
        };
        let parentheses = show && number.negative && (!self.is_compact() || power == 0)
            && matches!(prefix, Some((_, true)));
        if parentheses {
            put("literal", "(")?;
        } else if show && number.negative {
            put("minusSign", "-")?;
        } else if show {
            put("plusSign", "+")?;
        }
        if let Some((symbol, _)) = prefix {
            put("currency", symbol)?;
            if matches!(number.size, Size::Finite(_)) && symbol.ends_with(char::is_alphabetic) {
                put("literal", "\u{a0}")?;
            }
        }
        let mut one = false;
        match number.size {
            Size::NotANumber => put("nan", "NaN")?,
            Size::Infinite => put("infinity", "∞")?,
            Size::Finite(n) => {
                let (whole, fraction) = n.text(self.whole as usize, after);
                one = power == 0 && fraction.is_empty() && whole.trim_start_matches('0') == "1";
                let from = match self.grouping {
                    NOT_GROUPED => usize::MAX,
                    TWO_BEFORE_A_GROUP => 5,
                    0 if self.is_compact() => 5,
                    _ => 4,
                };
                let first = if whole.len() < from { whole.len() } else { (whole.len() - 1) % 3 + 1 };
                let (head, mut rest) = whole.split_at(first);
                put("integer", head)?;
                while !rest.is_empty() {
                    let (group, more) = rest.split_at(3);
                    put("group", ",")?;
                    put("integer", group)?;
                    rest = more;
                }
                if !fraction.is_empty() {
                    put("decimal", ".")?;
                    put("fraction", &fraction)?;
                }
                if scientific {
                    put("exponentSeparator", "E")?;
                    if power < 0 {
                        put("exponentMinusSign", "-")?;
                    }
                    put("exponentInteger", &power.unsigned_abs().to_string())?;
                } else if power > 0 {
                    let (short, long) = THOUSANDS[power as usize - 1];
                    if self.notation == COMPACT_LONG && prefix.is_none() {
                        put("literal", " ")?;
                        put("compact", long)?;
                    } else {
                        put("compact", short)?;
                    }
                }
            }
        }
        match self.style {
            Style::Percent => put(if self.is_compact() { "unit" } else { "percentSign" }, "%")?,
            Style::Currency { code, display: CURRENCY_NAME, .. } => {
                put("literal", " ")?;
                put("currency", currency_names::name(&code, one))?;
            }
            Style::Unit { unit, display } => {
                let label = unit_text(unit, display, one);
                if label.starts_with(' ') {
                    put("literal", " ")?;
                }
                put("unit", label.trim_start())?;
            }
            _ => {}
        }
        if parentheses {
            put("literal", ")")?;
        }
        Ok(())
    }
}

/// What the compact notation counts in, from a thousand on, in letters and in words.
const THOUSANDS: [(&str, &str); 4] = [("K", "thousand"), ("M", "million"), ("B", "billion"), ("T", "trillion")];

fn text<'s, S: Store>(cx: &'s Scope<'_, S>, settings: Settings, number: Number) -> Out<'s> {
    let mut result = String::new();
    settings.write(number, |_, text| {
        result.push_str(text);
        Ok(())
    })?;
    cx.string(&result)
}

/// `toLocaleString` of the number or BigInt `value`, for `asker`.
pub(crate) fn to_locale_string<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    value: Local,
    args: &Args<'s>,
    asker: &'static str,
) -> Out<'s> {
    let locale = locale(cx, args.get(0))?;
    let settings = if cx.is_undefined(args.get(1)) {
        Settings::plain(locale)
    } else {
        Settings::read(cx, locale, &Options::new(cx, args.get(1), asker)?)?
    };
    text(cx, settings, Number::of(cx, value)?)
}

/// `Intl.NumberFormat(locales, options)`, with `new` or without.
fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_none()
        && cx.is_object(args.this())
        && cx.ordinary_has_instance(args.callee(), args.this())?
    {
        // An old way to make a class of one's own, which gives back `this` with the format hidden in it.
        return Err(Halt::Unsupported("Intl.NumberFormat called on an object that inherits from it"));
    }
    let made = create_from(cx, &args, PROTO, Class::NumberFormat, SLOTS)?;
    let locale = locale(cx, args.get(0))?;
    let settings = Settings::read(cx, locale, &Options::new(cx, args.get(1), "Intl.NumberFormat")?)?;
    cx.set_slot(made, SETTINGS, cx.number(settings.format_bits()));
    cx.set_slot(made, BOUND, cx.undefined());
    Ok(made)
}

fn supported<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    supported_locales_of(cx, &args, "Intl.NumberFormat.supportedLocalesOf")
}

fn is_format<S: Store>(cx: &Scope<'_, S>, value: Local) -> bool {
    cx.is_object(value) && cx.class(value) == Class::NumberFormat
}

fn settings_of<S: Store>(cx: &Scope<'_, S>, format: Local) -> Result<Settings, Halt> {
    let scope = cx.child();
    Ok(Settings::from_format_bits(scope.to_number(scope.slot(format, SETTINGS)?)?))
}

/// `UnwrapNumberFormat`. No object has a format hidden in it, see [`construct`].
fn unwrap<'s, S: Store>(cx: &Scope<'_, S>, this: Local<'s>, method: &str) -> Result<Local<'s>, Halt> {
    if is_format(cx, this) {
        Ok(this)
    } else if cx.is_object(this) {
        Err(cx.type_error("Method UnwrapNumberFormat called on incompatible receiver undefined"))
    } else {
        Err(wrong_receiver(cx, this, method))
    }
}

/// The getter `format`: a function that belongs to the format, the same each time.
fn format<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = unwrap(cx, args.this(), "get Intl.NumberFormat.prototype.format")?;
    let bound = cx.slot(this, BOUND)?;
    if !cx.is_undefined(bound) {
        return Ok(bound);
    }
    let bound = cx.closure("", 1, bound_format::<S>, false, 1)?;
    cx.set_slot(bound, 0, this);
    cx.set_slot(this, BOUND, bound);
    Ok(bound)
}

fn bound_format<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let settings = settings_of(cx, cx.slot(args.callee(), 0)?)?;
    text(cx, settings, Number::of(cx, args.get(0))?)
}

fn format_to_parts<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if !is_format(cx, args.this()) {
        return Err(wrong_receiver(cx, args.this(), "Intl.NumberFormat.prototype.formatToParts"));
    }
    let settings = settings_of(cx, args.this())?;
    let number = Number::of(cx, args.get(0))?;
    let list = cx.array()?;
    let mut i = 0;
    settings.write(number, |name, text| {
        let each = cx.child();
        let piece = each.object()?;
        each.create(piece, each.key("type")?, each.string(name)?)?;
        each.create(piece, each.key("value")?, each.string(text)?)?;
        each.create(list, Key::Index(i), piece)?;
        i += 1;
        Ok(())
    })?;
    Ok(list)
}

fn resolved_options<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = unwrap(cx, args.this(), "Intl.NumberFormat.prototype.resolvedOptions")?;
    let settings = settings_of(cx, this)?;
    let found = cx.object()?;
    let put = |name: &str, value: Local| cx.create(found, cx.key(name)?, value).map(|_| ());
    let say = |name: &str, text: &str| put(name, cx.string(text)?);
    let count = |name: &str, number: u32| put(name, cx.int(number as i32));
    say("locale", ENGLISH[settings.locale])?;
    say("numberingSystem", "latn")?;
    match settings.style {
        Style::Decimal => say("style", "decimal")?,
        Style::Percent => say("style", "percent")?,
        Style::Currency { code, display, accounting } => {
            say("style", "currency")?;
            say("currency", std::str::from_utf8(&code).expect("currency codes are ASCII"))?;
            say("currencyDisplay", CURRENCY_DISPLAYS[display])?;
            // With signs disabled Chrome reports the standard pattern even if accounting was requested.
            let accounting = accounting && SIGNS[settings.sign] != "never";
            say("currencySign", CURRENCY_SIGNS[usize::from(accounting)])?;
        }
        Style::Unit { unit, display } => {
            say("style", "unit")?;
            say("unit", &unit_name(unit))?;
            say("unitDisplay", UNIT_DISPLAYS[display])?;
        }
    }
    count("minimumIntegerDigits", settings.whole)?;
    let (fraction, significant) = match settings.digits {
        Digits::Fraction { least, most } => (Some((least, most)), None),
        Digits::Significant { least, most } => (None, Some((least, most))),
        Digits::Short => (Some((0, 0)), Some((1, 2))),
        Digits::Increment { places, .. } => (Some((places, places)), None),
    };
    if let Some((least, most)) = fraction {
        count("minimumFractionDigits", least)?;
        count("maximumFractionDigits", most)?;
    }
    if let Some((least, most)) = significant {
        count("minimumSignificantDigits", least)?;
        count("maximumSignificantDigits", most)?;
    }
    match GROUPINGS.get(settings.grouping) {
        Some(name) => say("useGrouping", name)?,
        None => put("useGrouping", cx.boolean(false))?,
    }
    say("notation", if settings.is_compact() { "compact" } else { NOTATIONS[settings.notation] })?;
    if settings.is_compact() {
        say("compactDisplay", if settings.notation == COMPACT_LONG { "long" } else { "short" })?;
    }
    say("signDisplay", SIGNS[settings.sign])?;
    count("roundingIncrement", settings.digits.increment())?;
    say("roundingMode", ROUNDINGS[settings.rounding])?;
    say("roundingPriority", if settings.digits == Digits::Short { "morePrecision" } else { "auto" })?;
    say("trailingZeroDisplay", if settings.strip { "stripIfInteger" } else { "auto" })?;
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::{Digits, Settings, Style};

    #[test]
    fn settings_fit_one_number() {
        assert_eq!(super::WIDTHS.iter().sum::<u32>(), 31);
        let all = Settings {
            locale: 1,
            style: Style::Decimal,
            notation: 2,
            grouping: 3,
            sign: 4,
            rounding: 8,
            strip: true,
            whole: 21,
            digits: Digits::Fraction { least: 99, most: 100 },
        };
        let digits = [all.digits, Digits::Significant { least: 1, most: 21 }, Digits::Short, Digits::Increment { places: 100, index: 14 }];
        for settings in digits.map(|digits| Settings { digits, ..all }).into_iter().chain([Settings::plain(0)]) {
            assert!(settings.packed() >= 0);
            assert_eq!(Settings::unpacked(settings.packed()), settings);
            let currency = Style::Currency { code: *b"ZZZ", display: 2, accounting: true };
            for style in [Style::Decimal, Style::Percent, currency, Style::Unit { unit: 44, display: 2 }] {
                let format = Settings { style, ..settings };
                assert_eq!(Settings::from_format_bits(format.format_bits()), format);
            }
        }
    }
}
