//! English relative time. The automatic phrases and the decimal quantity round separately.
use super::number_format::{numbering_system, Number, Settings, Size};
use super::{locale, supported_locales_of, Options, ENGLISH};
use crate::iterator::wrong_receiver;
use crate::message::{tell, Part};
use crate::{built, link, members, Out};
use sg_vm::{names, Args, Attrs, Class, ErrorKind, Halt, Key, Local, Scope, Store};

const STYLES: [&str; 3] = ["long", "short", "narrow"];
const NUMERIC: [&str; 2] = ["always", "auto"];
const UNITS: [&str; 8] = ["second", "minute", "hour", "day", "week", "month", "quarter", "year"];
const SHORT: [&str; 8] = ["sec.", "min.", "hr.", "day", "wk.", "mo.", "qtr.", "yr."];
const NARROW: [&str; 8] = ["s", "m", "h", "d", "w", "mo", "q", "y"];

pub(super) fn install<S: Store>(outer: &Scope<'_, S>, intl: Local) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.object()?;
    let maker = cx.constructor("RelativeTimeFormat", 0, construct::<S>)?;
    cx.define(maker, names::PROTOTYPE, proto, Attrs::NONE)?;
    members(&cx, maker, &[built("supportedLocalesOf", 1, supported::<S>)])?;
    cx.define(intl, cx.key("RelativeTimeFormat")?, maker, Attrs::HIDDEN)?;
    link(&cx, proto, maker)?;
    members(&cx, proto, &[
        built("resolvedOptions", 0, resolved::<S>),
        built("format", 2, format::<S, false>),
        built("formatToParts", 2, format::<S, true>),
    ])?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("Intl.RelativeTimeFormat")?, Attrs::CONFIGURABLE)
}

fn supported<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    supported_locales_of(cx, &args, "Intl.RelativeTimeFormat.supportedLocalesOf")
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let Some(target) = args.new_target() else {
        return Err(cx.type_error("Constructor Intl.RelativeTimeFormat requires 'new'"));
    };
    let proto = cx.get(target, names::PROTOTYPE)?;
    let proto = if cx.is_object(proto) { proto } else { cx.get(args.callee(), names::PROTOTYPE)? };
    let made = cx.object_with(proto, Class::RelativeTimeFormat, 1)?;
    let lang = locale(cx, args.get(0))?;
    let opts = Options::new(cx, args.get(1), "Intl.RelativeTimeFormat")?;
    opts.one_of("localeMatcher", &["best fit", "lookup"])?;
    numbering_system(cx, opts.get("numberingSystem")?)?;
    let style = opts.one_of("style", &STYLES)?;
    let numeric = opts.one_of("numeric", &NUMERIC)?;
    cx.set_slot(made, 0, cx.int(((lang * 3 + style) * 2 + numeric) as i32));
    Ok(made)
}

fn settings<S: Store>(cx: &Scope<'_, S>, this: Local, method: &str) -> Result<(usize, usize, usize), Halt> {
    if !cx.is_object(this) || cx.class(this) != Class::RelativeTimeFormat {
        return Err(wrong_receiver(cx, this, method));
    }
    let n = cx.to_int32(cx.slot(this, 0)?)? as usize;
    Ok((n / 6, (n / 2) % 3, n % 2))
}

fn resolved<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (lang, style, numeric) = settings(cx, args.this(), "Intl.RelativeTimeFormat.prototype.resolvedOptions")?;
    let result = cx.object()?;
    for (key, value) in [("locale", ENGLISH[lang]), ("style", STYLES[style]), ("numeric", NUMERIC[numeric]), ("numberingSystem", "latn")] {
        cx.create(result, cx.key(key)?, cx.string(value)?)?;
    }
    Ok(result)
}

fn phrase(value: f64, unit: usize, style: usize) -> Option<String> {
    let offset = (value * 100.0).round() as i32;
    let word = match (unit, offset) {
        (0, 0) => "now",
        (1, 0) => "this minute",
        (2, 0) => "this hour",
        (3, -100) => "yesterday",
        (3, 0) => "today",
        (3, 100) => "tomorrow",
        (4.., -100 | 0 | 100) => {
            let when = if offset < 0 { "last" } else if offset == 0 { "this" } else { "next" };
            let name = if style == 0 { UNITS[unit] } else { SHORT[unit] };
            return Some(format!("{when} {name}"));
        }
        _ => return None,
    };
    Some(word.to_owned())
}

fn format<'s, S: Store, const PARTS: bool>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let method = if PARTS { "Intl.RelativeTimeFormat.prototype.formatToParts" } else { "Intl.RelativeTimeFormat.prototype.format" };
    let (lang, style, numeric) = settings(cx, args.this(), method)?;
    let value = cx.to_number(args.get(0))?;
    let units = cx.to_units(args.get(1))?;
    if !value.is_finite() {
        return Err(cx.range_error(&format!("Value need to be finite number for {method}()")));
    }
    let singular = units.strip_suffix(&[u16::from(b's')]).unwrap_or(&units);
    let Some(unit) = UNITS.iter().position(|name| name.encode_utf16().eq(singular.iter().copied())) else {
        return Err(tell(cx, ErrorKind::Range, &[
            Part::Text("Invalid unit argument for "), Part::Text(method), Part::Text("() '"), Part::Units(&units), Part::Text("'"),
        ]));
    };
    let result = if PARTS { cx.array()? } else { cx.undefined() };
    let mut text = String::new();
    let mut put = |kind: &str, piece: &str| {
        if PARTS {
            let each = cx.child();
            let part = each.object()?;
            each.create(part, each.key("type")?, each.string(kind)?)?;
            each.create(part, names::VALUE, each.string(piece)?)?;
            if kind != "literal" {
                each.create(part, each.key("unit")?, each.string(UNITS[unit])?)?;
            }
            each.create(result, Key::Index(each.array_length(result)), part)?;
        } else {
            text.push_str(piece);
        }
        Ok::<_, Halt>(())
    };
    if let Some(word) = (numeric == 1).then(|| phrase(value, unit, style)).flatten() {
        put("literal", &word)?;
    } else {
        let mut number = Number::from_f64(value.abs())?;
        let Size::Finite(digits) = &mut number.size else { return Err(Halt::Unsupported("nonfinite relative time")) };
        digits.round_time();
        let one = digits.is_one();
        let past = value.is_sign_negative();
        if !past {
            put("literal", "in ")?;
        }
        Settings::plain(lang).write(number, &mut put)?;
        let mut suffix = String::new();
        if style != 2 {
            suffix.push(' ');
        }
        match style {
            0 => suffix.push_str(UNITS[unit]),
            1 if unit == 6 && !one => suffix.push_str("qtrs."),
            1 => suffix.push_str(SHORT[unit]),
            _ => suffix.push_str(NARROW[unit]),
        }
        if !one && (style == 0 || (style == 1 && unit == 3)) {
            suffix.push('s');
        }
        if past {
            suffix.push_str(" ago");
        }
        put("literal", &suffix)?;
    }
    if PARTS { Ok(result) } else { cx.string(&text) }
}
