//! Locale-specific list patterns. Empty elements still determine punctuation, but have no element part.
use super::{service_locale, supported_for, Options};
use crate::iterator::{wrong_receiver, Iteration};
use crate::message::complain;
use crate::string::text::{fill, lend, length};
use crate::{built, create_from, kept::LIST_FORMAT_PROTO, link, members, Out};
use sg_vm::{names, Args, Attrs, Class, Halt, Key, Local, Scope, Store};

const LANGS: &[&str] = &["en", "en-US", "en-GB", "de", "de-DE", "ja", "ja-JP", "fr", "fr-FR"];
const TYPES: [&str; 3] = ["conjunction", "disjunction", "unit"];
const STYLES: [&str; 3] = ["long", "short", "narrow"];

pub(super) fn install<S: Store>(cx: &Scope<'_, S>, intl: Local) -> Result<(), Halt> {
    let cx = cx.child();
    let proto = cx.object()?;
    cx.keep(LIST_FORMAT_PROTO, proto);
    let maker = cx.constructor("ListFormat", 0, construct::<S>)?;
    cx.define(maker, names::PROTOTYPE, proto, Attrs::NONE)?;
    members(&cx, maker, &[built("supportedLocalesOf", 1, supported::<S>)])?;
    cx.define(intl, cx.key("ListFormat")?, maker, Attrs::HIDDEN)?;
    link(&cx, proto, maker)?;
    members(&cx, proto, &[
        built("resolvedOptions", 0, resolved::<S>),
        built("format", 1, format::<S, false>),
        built("formatToParts", 1, format::<S, true>),
    ])?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("Intl.ListFormat")?, Attrs::CONFIGURABLE)
}

fn supported<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    supported_for(cx, &args, "Intl.ListFormat.supportedLocalesOf", LANGS)
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_none() {
        return Err(cx.type_error("Constructor Intl.ListFormat requires 'new'"));
    }
    let made = create_from(cx, &args, LIST_FORMAT_PROTO, Class::ListFormat, 1)?;
    let lang = service_locale(cx, args.get(0), LANGS)?;
    let given = args.get(1);
    if !cx.is_undefined(given) && !cx.is_object(given) {
        return Err(cx.type_error("invalid_argument"));
    }
    let options = Options::new(cx, given, "Intl.ListFormat")?;
    options.one_of("localeMatcher", &["best fit", "lookup"])?;
    let kind = options.one_of("type", &TYPES)?;
    let style = options.one_of("style", &STYLES)?;
    cx.set_slot(made, 0, cx.int(((lang * TYPES.len() + kind) * STYLES.len() + style) as i32));
    Ok(made)
}

fn settings<S: Store>(cx: &Scope<'_, S>, this: Local, method: &str) -> Result<(usize, usize, usize), Halt> {
    if !cx.is_object(this) || cx.class(this) != Class::ListFormat {
        return Err(wrong_receiver(cx, this, method));
    }
    let n = cx.to_int32(cx.slot(this, 0)?)? as usize;
    let k = n / STYLES.len();
    Ok((k / TYPES.len(), k % TYPES.len(), n % STYLES.len()))
}

fn resolved<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (lang, kind, style) = settings(cx, args.this(), "Intl.ListFormat.prototype.resolvedOptions")?;
    let result = cx.object()?;
    for (key, value) in [("locale", LANGS[lang]), ("type", TYPES[kind]), ("style", STYLES[style])] {
        cx.create(result, cx.key(key)?, cx.string(value)?)?;
    }
    Ok(result)
}

fn separator(lang: &str, kind: usize, style: usize, i: u32, count: u32) -> &'static str {
    if i == 0 {
        return "";
    }
    let last = i + 1 == count;
    match lang {
        "ja" | "ja-JP" => return match (kind, style) {
            (2, 2) => "",
            (2, _) => " ",
            (1, _) if last && count == 2 => "または",
            (1, _) if last => "、または",
            _ => "、",
        },
        "de" | "de-DE" if last => return match kind {
            1 => " oder ",
            2 if count == 2 => ", ",
            _ => " und ",
        },
        "fr" | "fr-FR" if last => return match (kind, style) {
            (1, _) => " ou ",
            (0, 2) => ", ",
            (2, 2) => " ",
            _ => " et ",
        },
        "en-GB" if last && kind != 2 => return match (kind, style) {
            (1, _) => " or ",
            (0, 2) => ", ",
            _ => " and ",
        },
        _ => {}
    }
    if (kind, style) == (2, 2) && !lang.starts_with("de") {
        return " ";
    }
    if i + 1 < count {
        return ", ";
    }
    match (kind, style, count == 2) {
        (0, 0, true) => " and ",
        (0, 0, false) => ", and ",
        (0, 1, true) => " & ",
        (0, 1, false) => ", & ",
        (1, _, true) => " or ",
        (1, _, false) => ", or ",
        _ => ", ",
    }
}

/// Keep strings rooted in a private array while the iterator runs. It may move them or throw.
/// No string contents need copying for element parts.
fn format<'s, S: Store, const PARTS: bool>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let method = if PARTS { "Intl.ListFormat.prototype.formatToParts" } else { "Intl.ListFormat.prototype.format" };
    let (lang, kind, style) = settings(cx, args.this(), method)?;
    let items = cx.array()?;
    let mut count = 0u32;
    let mut size = 0usize;
    if !cx.is_undefined(args.get(0)) {
        let iter = Iteration::open(cx, args.get(0))?;
        loop {
            let each = cx.child();
            let Some(value) = iter.step(&each)? else { break };
            if !each.is_string(value) {
                let error = complain(&each, "Iterable yielded ", value, " which is not a string");
                return Err(iter.close(&each, error));
            }
            size = size.saturating_add(length(&each, value));
            let index = count;
            count = count.checked_add(1).ok_or(Halt::Unsupported("a list this long"))?;
            each.create(items, Key::Index(index), value)?;
        }
    }
    let join = |i| separator(LANGS[lang], kind, style, i, count);
    if !PARTS {
        if count > 1 {
            size = size.saturating_add((count - 2) as usize * join(1).encode_utf16().count()).saturating_add(join(count - 1).encode_utf16().count());
        }
        return fill(cx, size, true, |out| {
            for i in 0..count {
                let each = cx.child();
                for unit in join(i).encode_utf16() {
                    out.push(unit);
                }
                lend(&each, each.get(items, Key::Index(i))?, |s| out.put(s));
            }
            Ok(())
        });
    }
    let parts = cx.array()?;
    let mut literal = String::new();
    for i in 0..count {
        let each = cx.child();
        let item = each.get(items, Key::Index(i))?;
        literal.push_str(join(i));
        let empty = length(&each, item) == 0;
        if !literal.is_empty() && (!empty || i + 1 == count) {
            part(&each, parts, "literal", each.string(&literal)?)?;
            literal.clear();
        }
        if !empty {
            part(&each, parts, "element", item)?;
        }
    }
    Ok(parts)
}

fn part<S: Store>(cx: &Scope<'_, S>, parts: Local, kind: &str, value: Local) -> Result<(), Halt> {
    let part = cx.object()?;
    cx.create(part, cx.key("type")?, cx.string(kind)?)?;
    cx.create(part, names::VALUE, value)?;
    cx.create(parts, Key::Index(cx.array_length(parts)), part)?;
    Ok(())
}
