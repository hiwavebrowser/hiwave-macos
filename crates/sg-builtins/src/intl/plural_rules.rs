//! `Intl.PluralRules` in English: which form of a word goes with a number, as in `1 day` and `2 days`, or `1st` and `2nd`.
use super::number_format::{read_digits, Digits, Number, Settings, Size, COMPACT, COMPACT_LONG, NOTATIONS};
use super::style::Style;
use super::{locale, supported_locales_of, Options, ENGLISH};
use crate::iterator::wrong_receiver;
use crate::{built, create_from, kept, link, members, Out};
use sg_vm::{names, Args, Attrs, Class, Halt, Key, Local, Scope, Store};

const PROTO: usize = kept::NUMBER + 1;
/// The slots of an object of the class: its [`Settings`], and whether it is for `1st, 2nd` and not for `1 day, 2 days`.
const SETTINGS: u8 = 0;
const ORDINAL: u8 = 1;
const SLOTS: u8 = 2;

pub(super) fn install<S: Store>(cx: &Scope<'_, S>, intl: Local) -> Result<(), Halt> {
    let cx = cx.child();
    let proto = cx.object()?;
    cx.keep(PROTO, proto);
    let maker = cx.constructor("PluralRules", 0, construct::<S>)?;
    cx.define(maker, names::PROTOTYPE, proto, Attrs::NONE)?;
    members(&cx, maker, &[built("supportedLocalesOf", 1, supported::<S>)])?;
    cx.define(intl, cx.key("PluralRules")?, maker, Attrs::HIDDEN)?;
    link(&cx, proto, maker)?;
    members(
        &cx,
        proto,
        &[built("resolvedOptions", 0, resolved_options::<S>), built("select", 1, select::<S>), built("selectRange", 2, select_range::<S>)],
    )?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("Intl.PluralRules")?, Attrs::CONFIGURABLE)
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_none() {
        return Err(cx.type_error("Constructor Intl.PluralRules requires 'new'"));
    }
    let made = create_from(cx, &args, PROTO, Class::PluralRules, SLOTS)?;
    let mut settings = Settings::plain(locale(cx, args.get(0))?);
    let options = Options::new(cx, args.get(1), "Intl.PluralRules")?;
    options.one_of("localeMatcher", &["best fit", "lookup"])?;
    let ordinal = options.one_of("type", &["cardinal", "ordinal"])? == 1;
    settings.notation = options.one_of("notation", &NOTATIONS)?;
    if settings.notation > COMPACT {
        return Err(Halt::Unsupported("a number in scientific notation"));
    }
    let long = options.one_of("compactDisplay", &["short", "long"])? == 1;
    settings.whole = options.number("minimumIntegerDigits", 1, 21)?.unwrap_or(1);
    settings.digits = read_digits(cx, &options, Style::Decimal, settings.notation, &mut settings.rounding, &mut settings.strip)?;
    if settings.notation == COMPACT && long {
        settings.notation = COMPACT_LONG;
    }
    cx.set_slot(made, SETTINGS, cx.int(settings.packed()));
    cx.set_slot(made, ORDINAL, cx.boolean(ordinal));
    Ok(made)
}

fn supported<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    supported_locales_of(cx, &args, "Intl.PluralRules.supportedLocalesOf")
}

/// What `this` was told.
fn rules_of<S: Store>(cx: &Scope<'_, S>, this: Local, method: &str) -> Result<(Settings, bool), Halt> {
    if !cx.is_object(this) || cx.class(this) != Class::PluralRules {
        return Err(wrong_receiver(cx, this, method));
    }
    let scope = cx.child();
    let settings = Settings::unpacked(scope.to_int32(scope.slot(this, SETTINGS)?)?);
    Ok((settings, scope.to_boolean(scope.slot(this, ORDINAL)?)))
}

/// The form that goes with `number` as `settings` would write it: `1.0 days`, but `1 day`.
fn form(settings: Settings, ordinal: bool, number: Number) -> &'static str {
    let negative = number.negative;
    let Size::Finite(mut number) = number.size else { return "other" };
    let (power, after) = settings.scale(&mut number, negative);
    number.shift(3 * power);
    if !ordinal {
        return if number.is_one() && (power != 0 || after == 0) { "one" } else { "other" };
    }
    match number.integer_suffix() {
        Some(11..=13) | None => "other",
        Some(n) => match n % 10 {
            1 => "one",
            2 => "two",
            3 => "few",
            _ => "other",
        },
    }
}

fn select<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (settings, ordinal) = rules_of(cx, args.this(), "Intl.PluralRules.prototype.select")?;
    cx.string(form(settings, ordinal, Number::from_f64(cx.to_number(args.get(0))?)?))
}

/// English cardinal and ordinal ranges always use "other", even for identical endpoints.
/// Check both arguments before coercing either, then convert both before rejecting NaN.
fn select_range<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    rules_of(cx, args.this(), "Intl.PluralRules.prototype.selectRange")?;
    let (start, end) = (args.get(0), args.get(1));
    if cx.is_undefined(start) {
        return Err(cx.type_error("Invalid startRange : undefined"));
    }
    if cx.is_undefined(end) {
        return Err(cx.type_error("Invalid endRange : undefined"));
    }
    let start = cx.to_number(start)?;
    let end = cx.to_number(end)?;
    if start.is_nan() {
        return Err(cx.range_error("Invalid startRange : NaN"));
    }
    if end.is_nan() {
        return Err(cx.range_error("Invalid endRange : NaN"));
    }
    cx.string("other")
}

fn resolved_options<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (settings, ordinal) = rules_of(cx, args.this(), "Intl.PluralRules.prototype.resolvedOptions")?;
    let found = cx.object()?;
    let put = |name: &str, value: Local| cx.create(found, cx.key(name)?, value).map(|_| ());
    let say = |name: &str, text: &str| put(name, cx.string(text)?);
    let count = |name: &str, number: u32| put(name, cx.int(number as i32));
    say("locale", ENGLISH[settings.locale])?;
    say("type", if ordinal { "ordinal" } else { "cardinal" })?;
    say("notation", if settings.is_compact() { "compact" } else { "standard" })?;
    if settings.is_compact() {
        say("compactDisplay", if settings.notation == COMPACT_LONG { "long" } else { "short" })?;
    }
    count("minimumIntegerDigits", settings.whole)?;
    let (name, least, most) = match settings.digits {
        Digits::Fraction { least, most } => ("FractionDigits", least, most),
        Digits::Significant { least, most } => ("SignificantDigits", least, most),
        Digits::Short => ("SignificantDigits", 1, 2),
        Digits::Increment { places, .. } => ("FractionDigits", places, places),
    };
    count(&format!("minimum{name}"), least)?;
    count(&format!("maximum{name}"), most)?;
    let forms: &[&str] = if ordinal { &["one", "two", "few", "other"] } else { &["one", "other"] };
    let list = cx.array()?;
    for (i, form) in (0..).zip(forms) {
        cx.create(list, Key::Index(i), cx.string(form)?)?;
    }
    put("pluralCategories", list)?;
    count("roundingIncrement", settings.digits.increment())?;
    say("roundingMode", super::number_format::ROUNDINGS[settings.rounding])?;
    say("roundingPriority", if settings.digits == Digits::Short { "morePrecision" } else { "auto" })?;
    say("trailingZeroDisplay", if settings.strip { "stripIfInteger" } else { "auto" })?;
    Ok(found)
}
