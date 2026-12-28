//! English display names. A sorted row holds the code, then long, short and narrow
//! forms for dialect and (languages only) standard. A repeated tail is stored once.
//! An empty first name marks a canonical fallback code without a translation.
mod language;
mod other;

use super::{is_language, is_region, is_script, locale, supported_locales_of, Options, ENGLISH};
use crate::iterator::wrong_receiver;
use crate::string::text::length;
use crate::{built, link, members, Out};
use sg_vm::{names, Args, Attrs, Class, Halt, Key, Local, Scope, Store};

const STYLES: [&str; 3] = ["long", "short", "narrow"];
const TYPES: [&str; 6] = ["language", "region", "script", "currency", "calendar", "dateTimeField"];
const FALLBACK: [&str; 2] = ["code", "none"];
const DISPLAY: [&str; 2] = ["dialect", "standard"];
const TABLES: [&[&str]; 6] = [
    language::LANGUAGE, other::REGION, other::SCRIPT, other::CURRENCY, other::CALENDAR, other::DATETIMEFIELD,
];

pub(super) fn install<S: Store>(outer: &Scope<'_, S>, intl: Local) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.object()?;
    let maker = cx.constructor("DisplayNames", 2, construct::<S>)?;
    cx.define(maker, names::PROTOTYPE, proto, Attrs::NONE)?;
    members(&cx, maker, &[built("supportedLocalesOf", 1, supported::<S>)])?;
    cx.define(intl, cx.key("DisplayNames")?, maker, Attrs::HIDDEN)?;
    link(&cx, proto, maker)?;
    members(&cx, proto, &[
        built("resolvedOptions", 0, resolved::<S>),
        built("of", 1, of::<S>),
    ])?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("Intl.DisplayNames")?, Attrs::CONFIGURABLE)
}

fn supported<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    supported_locales_of(cx, &args, "Intl.DisplayNames.supportedLocalesOf")
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let Some(target) = args.new_target() else {
        return Err(cx.type_error("Constructor Intl.DisplayNames requires 'new'"));
    };
    let proto = cx.get(target, names::PROTOTYPE)?;
    let proto = if cx.is_object(proto) { proto } else { cx.get(args.callee(), names::PROTOTYPE)? };
    let made = cx.object_with(proto, Class::DisplayNames, 1)?;
    let lang = locale(cx, args.get(0))?;
    if !cx.is_object(args.get(1)) {
        return Err(cx.type_error("invalid_argument"));
    }
    let opts = Options::new(cx, args.get(1), "Intl.DisplayNames")?;
    opts.one_of("localeMatcher", &["best fit", "lookup"])?;
    let style = opts.one_of("style", &STYLES)?;
    let value = opts.get("type")?;
    if cx.is_undefined(value) {
        return Err(cx.type_error("invalid_argument"));
    }
    let kind = opts.place("type", value, &TYPES)?;
    let fallback = opts.one_of("fallback", &FALLBACK)?;
    let display = opts.one_of("languageDisplay", &DISPLAY)?;
    let packed = (((lang * 3 + style) * 6 + kind) * 2 + fallback) * 2 + display;
    cx.set_slot(made, 0, cx.int(packed as i32));
    Ok(made)
}

struct Settings {
    lang: usize,
    style: usize,
    kind: usize,
    fallback: usize,
    display: usize,
}

fn settings<S: Store>(cx: &Scope<'_, S>, this: Local, method: &str) -> Result<Settings, Halt> {
    if !cx.is_object(this) || cx.class(this) != Class::DisplayNames {
        return Err(wrong_receiver(cx, this, method));
    }
    let n = cx.to_int32(cx.slot(this, 0)?)? as usize;
    Ok(Settings { lang: n / 72, style: n / 24 % 3, kind: n / 4 % 6, fallback: n / 2 % 2, display: n % 2 })
}

fn resolved<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let s = settings(cx, args.this(), "Intl.DisplayNames.prototype.resolvedOptions")?;
    let result = cx.object()?;
    for (key, value) in [
        ("locale", ENGLISH[s.lang]), ("style", STYLES[s.style]),
        ("type", TYPES[s.kind]), ("fallback", FALLBACK[s.fallback]),
    ] {
        cx.create(result, cx.key(key)?, cx.string(value)?)?;
    }
    if s.kind == 0 {
        cx.create(result, cx.key("languageDisplay")?, cx.string(DISPLAY[s.display])?)?;
    }
    Ok(result)
}

fn lookup(kind: usize, key: &str) -> Option<&'static str> {
    let rows = TABLES[kind];
    let i = rows.binary_search_by(|row| row.split('|').next().unwrap_or("").cmp(key)).ok()?;
    Some(rows[i].split_once('|')?.1)
}

fn of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let s = settings(cx, args.this(), "Intl.DisplayNames.prototype.of")?;
    let original = cx.to_string(args.get(0))?;
    let invalid = || cx.range_error("invalid_argument");
    if length(cx, original) > 128 {
        return match s.kind {
            0 | 4 => Err(Halt::Unsupported("long display name code")),
            _ => Err(invalid()),
        };
    }
    let mut key = String::from_utf16_lossy(&cx.units(original));
    let valid = match s.kind {
        0 => {
            key.make_ascii_lowercase();
            let mut parts = key.split('-').peekable();
            let language = parts.next().is_some_and(is_language);
            parts.next_if(|p| is_script(p));
            parts.next_if(|p| is_region(p));
            if language && parts.peek().is_some_and(|p| p.len() >= 4) {
                return Err(Halt::Unsupported("language variants in display names"));
            }
            language && parts.next().is_none()
        }
        1 => is_region(&key),
        2 => is_script(&key),
        3 => {
            key.make_ascii_uppercase();
            key.len() == 3 && key.bytes().all(|b| b.is_ascii_uppercase())
        }
        4 => key.split('-').all(|p| (3..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric())),
        _ => true,
    };
    if !valid {
        return Err(invalid());
    }
    if let Some(names) = lookup(s.kind, &key) {
        if let Some(code) = names.strip_prefix('|') {
            return if s.fallback == 0 { cx.string(code) } else { Ok(cx.undefined()) };
        }
        let index = s.style + if s.kind == 0 { 3 * s.display } else { 0 };
        return cx.string(names.split('|').take(index + 1).last().unwrap_or(names));
    }
    match s.kind {
        5 => Err(invalid()),
        0 if key.contains('-') => Err(Halt::Unsupported("unlisted compound display language")),
        _ if s.fallback != 0 => Ok(cx.undefined()),
        0 => cx.string(&key),
        _ => Ok(original),
    }
}
