//! `Intl.NumberFormat` in English, and what `toLocaleString` of numbers does with it.
//!
//! Built: the styles `decimal` and `percent`, the notations `standard` and `compact`, digits, grouping and signs. Other
//! styles, notations and ways of rounding stop the program, once their options were read.
use super::decimal::{exponent, Decimal};
use super::{invalid, locale, supported_locales_of, within, Options, ENGLISH};
use crate::iterator::wrong_receiver;
use crate::string::text::{length, work};
use crate::{absent, built, create_from, kept, link, members, Out};
use sg_vm::{
    is_space, names, string_to_number, with_number_text, Args, Attrs, Class, Halt, Hint, Key, Kind, Local, Scope, Store,
};

const PROTO: usize = kept::NUMBER;
/// The slots of an object of the class: its [`Settings`], and the function `format` gave, once it did.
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
    absent(&cx, proto, &["formatRange", "formatRangeToParts"])?;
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
}

/// What a format was told. The numbers are places in the lists below, which are in the order of [`Options::one_of`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Settings {
    pub(super) locale: usize,
    percent: bool,
    pub(super) notation: usize,
    grouping: usize,
    sign: usize,
    /// The least number of digits before the point.
    pub(super) whole: u32,
    pub(super) digits: Digits,
}

pub(super) const NOTATIONS: [&str; 4] = ["standard", "compact", "scientific", "engineering"];
pub(super) const COMPACT: usize = 1;
/// The compact notation in words.
pub(super) const COMPACT_LONG: usize = 2;
const GROUPINGS: [&str; 3] = ["auto", "always", "min2"];
const ALWAYS_GROUPED: usize = 1;
const TWO_BEFORE_A_GROUP: usize = 2;
const NOT_GROUPED: usize = 3;
const SIGNS: [&str; 5] = ["auto", "never", "always", "exceptZero", "negative"];
const ROUNDINGS: [&str; 9] =
    ["halfExpand", "ceil", "floor", "expand", "trunc", "halfCeil", "halfFloor", "halfTrunc", "halfEven"];
const INCREMENTS: [u32; 15] = [1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 2500, 5000];

/// The bits [`Settings::packed`] gives each of its numbers.
const WIDTHS: [u32; 9] = [1, 1, 2, 2, 3, 5, 2, 7, 7];

impl Settings {
    pub(super) const fn plain(locale: usize) -> Settings {
        Settings {
            locale,
            percent: false,
            notation: 0,
            grouping: 0,
            sign: 0,
            whole: 1,
            digits: Digits::Fraction { least: 0, most: 3 },
        }
    }

    /// The options, read in Chrome's order.
    fn read<S: Store>(cx: &Scope<'_, S>, locale: usize, options: &Options<'_, '_, S>) -> Result<Settings, Halt> {
        options.one_of("localeMatcher", &["best fit", "lookup"])?;
        numbering_system(cx, options.get("numberingSystem")?)?;
        let style = options.one_of("style", &["decimal", "percent", "currency", "unit"])?;
        let currency = options.get("currency")?;
        if !cx.is_undefined(currency) {
            currency_code(cx, currency)?;
        } else if style == 2 {
            return Err(cx.type_error("Currency code is required with currency style."));
        }
        options.one_of("currencyDisplay", &["symbol", "code", "narrowSymbol", "name"])?;
        options.one_of("currencySign", &["standard", "accounting"])?;
        if !cx.is_undefined(options.get("unit")?) {
            return Err(Halt::Unsupported("a number with a unit"));
        }
        options.one_of("unitDisplay", &["short", "narrow", "long"])?;
        if style > 1 {
            return Err(Halt::Unsupported("a number with a currency or a unit"));
        }
        let percent = style == 1;
        let mut notation = options.one_of("notation", &NOTATIONS)?;
        if notation > COMPACT {
            return Err(Halt::Unsupported("a number in scientific notation"));
        }
        let whole = options.number("minimumIntegerDigits", 1, 21)?.unwrap_or(1);
        let digits = read_digits(cx, options, percent, notation == COMPACT)?;
        let long = options.one_of("compactDisplay", &["short", "long"])? == 1;
        let grouping = grouping(cx, options)?.unwrap_or(if notation == COMPACT { TWO_BEFORE_A_GROUP } else { 0 });
        let sign = options.one_of("signDisplay", &SIGNS)?;
        if notation == COMPACT && long {
            notation = COMPACT_LONG;
        }
        Ok(Settings { locale, percent, notation, grouping, sign, whole, digits })
    }

    /// All of it in one number that is not negative.
    pub(super) fn packed(&self) -> i32 {
        let (kind, least, most) = match self.digits {
            Digits::Fraction { least, most } => (0, least, most),
            Digits::Significant { least, most } => (1, least, most),
            Digits::Short => (2, 0, 0),
        };
        let parts = [
            self.locale as u32,
            u32::from(self.percent),
            self.notation as u32,
            self.grouping as u32,
            self.sign as u32,
            self.whole,
            kind,
            least,
            most,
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
        let [locale, percent, notation, grouping, sign, whole, kind, least, most] = parts;
        let digits = match kind {
            0 => Digits::Fraction { least, most },
            1 => Digits::Significant { least, most },
            _ => Digits::Short,
        };
        Settings {
            locale: locale as usize,
            percent: percent == 1,
            notation: notation as usize,
            grouping: grouping as usize,
            sign: sign as usize,
            whole,
            digits,
        }
    }
}

/// Only the digits 0 to 9 are built; what cannot be the name of a set of digits is an error.
fn numbering_system<S: Store>(cx: &Scope<'_, S>, value: Local) -> Result<(), Halt> {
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

/// Checked whatever the style is.
fn currency_code<S: Store>(cx: &Scope<'_, S>, value: Local) -> Result<(), Halt> {
    let units = cx.to_units(value)?;
    if units.len() == 3 && units.iter().all(|unit| u8::try_from(*unit).is_ok_and(|c| c.is_ascii_alphabetic())) {
        Ok(())
    } else {
        Err(invalid(cx, "Invalid currency code : ", &units))
    }
}

/// `SetNumberFormatDigitOptions`. The numbers of digits are read before the ways of rounding and converted after them.
pub(super) fn read_digits<S: Store>(
    cx: &Scope<'_, S>,
    options: &Options<'_, '_, S>,
    percent: bool,
    compact: bool,
) -> Result<Digits, Halt> {
    const FRACTION: [&str; 2] = ["minimumFractionDigits", "maximumFractionDigits"];
    const SIGNIFICANT: [&str; 2] = ["minimumSignificantDigits", "maximumSignificantDigits"];
    let fraction = [options.get(FRACTION[0])?, options.get(FRACTION[1])?];
    let significant = [options.get(SIGNIFICANT[0])?, options.get(SIGNIFICANT[1])?];
    let increment = options.number("roundingIncrement", 1, 5000)?.unwrap_or(1);
    if !INCREMENTS.contains(&increment) {
        return Err(cx.range_error("roundingIncrement value is out of range."));
    }
    let otherwise = options.one_of("roundingMode", &ROUNDINGS)?
        + options.one_of("roundingPriority", &["auto", "morePrecision", "lessPrecision"])?
        + options.one_of("trailingZeroDisplay", &["auto", "stripIfInteger"])?;
    if otherwise != 0 || increment != 1 {
        return Err(Halt::Unsupported("a number rounded in another way than usual"));
    }
    let given = |pair: [Local; 2]| pair.iter().any(|value| !cx.is_undefined(*value));
    if given(significant) {
        let least = within(cx, SIGNIFICANT[0], significant[0], 1, 21)?.unwrap_or(1);
        let most = within(cx, SIGNIFICANT[1], significant[1], least, 21)?.unwrap_or(21);
        return Ok(Digits::Significant { least, most });
    }
    if compact && !given(fraction) {
        return Ok(Digits::Short);
    }
    let usual = if percent { 0 } else { 3 };
    let least = within(cx, FRACTION[0], fraction[0], 0, 100)?;
    let most = within(cx, FRACTION[1], fraction[1], 0, 100)?;
    match (least, most) {
        (Some(least), Some(most)) if least > most => {
            Err(cx.range_error("maximumFractionDigits value is out of range."))
        }
        (Some(least), most) => Ok(Digits::Fraction { least, most: most.unwrap_or(usual.max(least)) }),
        (None, most) => Ok(Digits::Fraction { least: 0, most: most.unwrap_or(usual) }),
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
    negative: bool,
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

/// A piece of the text, and what `formatToParts` calls it.
type Piece = (&'static str, String);

impl Settings {
    pub(super) fn is_compact(&self) -> bool {
        self.notation >= COMPACT
    }

    /// Rounds `number`, and says how many digits it has to show after the point.
    fn round(&self, number: &mut Decimal) -> usize {
        let least = match self.digits {
            Digits::Fraction { least, most } => {
                number.round(-i64::from(most));
                i64::from(least)
            }
            Digits::Significant { least, most } => {
                number.round(number.magnitude() + 1 - i64::from(most));
                i64::from(least) - 1 - number.magnitude()
            }
            Digits::Short => {
                number.round((number.magnitude() - 1).min(0));
                0
            }
        };
        usize::try_from(least).unwrap_or(0)
    }

    /// Rounds `number`, which the compact notation counts in thousands, millions and so on: gives how many times a
    /// thousand was taken out of it, and how many digits it has to show after the point.
    pub(super) fn scale(&self, number: &mut Decimal) -> (i64, usize) {
        if !self.is_compact() {
            return (0, self.round(number));
        }
        let most = THOUSANDS.len() as i64;
        let power = (number.magnitude() / 3).clamp(0, most);
        number.shift(-3 * power);
        let after = self.round(number);
        // Rounded up to a thousand of a thing, it is one of the next: 999,999 is `1M`.
        if number.magnitude() == 3 && power < most {
            number.shift(-3);
            return (power + 1, self.round(number));
        }
        (power, after)
    }

    /// The pieces of `number`'s text in their order.
    fn write(&self, number: Number) -> Vec<Piece> {
        let mut pieces = Vec::new();
        let mut power = 0;
        // Zero as it is shown: a number that was rounded to it is one too.
        let mut nothing = false;
        match number.size {
            Size::NotANumber => {
                nothing = true;
                pieces.push(("nan", "NaN".to_owned()));
            }
            Size::Infinite => pieces.push(("infinity", "∞".to_owned())),
            Size::Finite(mut number) => {
                if self.percent {
                    number.shift(2);
                }
                let after;
                (power, after) = self.scale(&mut number);
                nothing = number.is_zero();
                self.write_digits(&number, after, &mut pieces);
            }
        }
        if let Some((short, long)) = usize::try_from(power - 1).ok().and_then(|at| THOUSANDS.get(at)) {
            if self.notation == COMPACT_LONG {
                pieces.push(("literal", " ".to_owned()));
                pieces.push(("compact", (*long).to_owned()));
            } else {
                pieces.push(("compact", (*short).to_owned()));
            }
        }
        if self.percent {
            pieces.push((if self.is_compact() { "unit" } else { "percentSign" }, "%".to_owned()));
        }
        let (minus, plus) = (Some(("minusSign", "-")), Some(("plusSign", "+")));
        let either = if number.negative { minus } else { plus };
        let sign = match SIGNS[self.sign] {
            "never" => None,
            "always" => either,
            "exceptZero" if nothing => None,
            "exceptZero" => either,
            "negative" if nothing => None,
            _ if number.negative => minus,
            _ => None,
        };
        if let Some((name, text)) = sign {
            pieces.insert(0, (name, text.to_owned()));
        }
        pieces
    }

    fn write_digits(&self, number: &Decimal, after: usize, pieces: &mut Vec<Piece>) {
        let (whole, fraction) = number.text(self.whole as usize, after);
        // How many digits there are before the first is set apart from the rest.
        let from = match self.grouping {
            NOT_GROUPED => usize::MAX,
            TWO_BEFORE_A_GROUP => 5,
            0 if self.is_compact() => 5,
            _ => 4,
        };
        // One to three digits, then always three.
        let first = if whole.len() < from { whole.len() } else { (whole.len() - 1) % 3 + 1 };
        let (head, mut rest) = whole.split_at(first);
        pieces.push(("integer", head.to_owned()));
        while !rest.is_empty() {
            let (group, more) = rest.split_at(3);
            pieces.push(("group", ",".to_owned()));
            pieces.push(("integer", group.to_owned()));
            rest = more;
        }
        if !fraction.is_empty() {
            pieces.push(("decimal", ".".to_owned()));
            pieces.push(("fraction", fraction));
        }
    }
}

/// What the compact notation counts in, from a thousand on, in letters and in words.
const THOUSANDS: [(&str, &str); 4] = [("K", "thousand"), ("M", "million"), ("B", "billion"), ("T", "trillion")];

fn text<'s, S: Store>(cx: &'s Scope<'_, S>, settings: Settings, number: Number) -> Out<'s> {
    cx.string(&settings.write(number).into_iter().map(|(_, text)| text).collect::<String>())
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
    cx.set_slot(made, SETTINGS, cx.int(settings.packed()));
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
    Ok(Settings::unpacked(scope.to_int32(scope.slot(format, SETTINGS)?)?))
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
    let pieces = settings_of(cx, args.this())?.write(Number::of(cx, args.get(0))?);
    let list = cx.array()?;
    for (i, (name, text)) in (0..).zip(pieces) {
        let each = cx.child();
        let piece = each.object()?;
        each.create(piece, each.key("type")?, each.string(name)?)?;
        each.create(piece, each.key("value")?, each.string(&text)?)?;
        each.create(list, Key::Index(i), piece)?;
    }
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
    say("style", if settings.percent { "percent" } else { "decimal" })?;
    count("minimumIntegerDigits", settings.whole)?;
    let (fraction, significant) = match settings.digits {
        Digits::Fraction { least, most } => (Some((least, most)), None),
        Digits::Significant { least, most } => (None, Some((least, most))),
        Digits::Short => (Some((0, 0)), Some((1, 2))),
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
    say("notation", if settings.is_compact() { "compact" } else { "standard" })?;
    if settings.is_compact() {
        say("compactDisplay", if settings.notation == COMPACT_LONG { "long" } else { "short" })?;
    }
    say("signDisplay", SIGNS[settings.sign])?;
    count("roundingIncrement", 1)?;
    say("roundingMode", "halfExpand")?;
    say("roundingPriority", if settings.digits == Digits::Short { "morePrecision" } else { "auto" })?;
    say("trailingZeroDisplay", "auto")?;
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::{Digits, Settings};

    #[test]
    fn settings_fit_one_number() {
        let all = Settings {
            locale: 1,
            percent: true,
            notation: 2,
            grouping: 3,
            sign: 4,
            whole: 21,
            digits: Digits::Fraction { least: 99, most: 100 },
        };
        let digits = [all.digits, Digits::Significant { least: 1, most: 21 }, Digits::Short];
        for settings in digits.map(|digits| Settings { digits, ..all }).into_iter().chain([Settings::plain(0)]) {
            assert!(settings.packed() >= 0);
            assert_eq!(Settings::unpacked(settings.packed()), settings);
        }
    }
}
