//! Locale-aware sort collation. Use the installed ICU provider without copying either input.
use super::{invalid, service_locale, supported_for, Options};
use crate::iterator::wrong_receiver;
use crate::string::text::{length, work};
use crate::{built, link, members, Out};
use sg_vm::{names, Args, Attrs, Class, Collation, Halt, Key, Local, Scope, Store};

const LANGS: &[&str] = &["en", "en-US", "de", "de-DE", "ja", "ja-JP", "sv"];
const CASE: [&str; 3] = ["false", "upper", "lower"];
const SENSITIVITY: [&str; 4] = ["variant", "base", "accent", "case"];
const SETTINGS: u8 = 0;
const BOUND: u8 = 1;

pub(super) fn install<S: Store>(outer: &Scope<'_, S>, intl: Local) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.object()?;
    let maker = cx.constructor("Collator", 0, construct::<S>)?;
    cx.define(maker, names::PROTOTYPE, proto, Attrs::NONE)?;
    members(&cx, maker, &[built("supportedLocalesOf", 1, supported::<S>)])?;
    cx.define(intl, cx.key("Collator")?, maker, Attrs::HIDDEN)?;
    link(&cx, proto, maker)?;
    members(&cx, proto, &[built("resolvedOptions", 0, resolved::<S>)])?;
    cx.define_accessor(proto, cx.key("compare")?, cx.function("get compare", 0, getter::<S>)?, cx.undefined(), Attrs::CONFIGURABLE)?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("Intl.Collator")?, Attrs::CONFIGURABLE)
}

fn supported<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    supported_for(cx, &args, "Intl.Collator.supportedLocalesOf", LANGS)
}

fn read<S: Store>(cx: &Scope<'_, S>, locales: Local, options: Local) -> Result<i32, Halt> {
    let lang = service_locale(cx, locales, LANGS)?;
    let opts = Options::new(cx, options, "Intl.Collator")?;
    let usage = opts.one_of("usage", &["sort", "search"])?;
    opts.one_of("localeMatcher", &["best fit", "lookup"])?;
    let collation = opts.get("collation")?;
    if !cx.is_undefined(collation) {
        let units = cx.to_units(collation)?;
        let letter = |u: &u16| u8::try_from(*u).is_ok_and(|c| c.is_ascii_alphanumeric());
        if units.split(|&u| u == 45).any(|p| !(3..=8).contains(&p.len()) || !p.iter().all(letter)) {
            return Err(invalid(cx, "Invalid collation : ", &units));
        }
        if !"default".encode_utf16().eq(units) {
            return Err(Halt::Unsupported("a named collation"));
        }
    }
    let numeric = cx.to_boolean(opts.get("numeric")?);
    let case = opts.one_of("caseFirst", &CASE)?;
    let sensitivity = opts.one_of("sensitivity", &SENSITIVITY)?;
    let ignore = cx.to_boolean(opts.get("ignorePunctuation")?);
    if usage != 0 {
        return Err(Halt::Unsupported("search collation"));
    }
    Ok(((lang << 6) | (case << 4) | (sensitivity << 2) | ((numeric as usize) << 1) | ignore as usize) as i32)
}

fn unpack(bits: i32) -> Collation {
    Collation {
        locale: super::resolved_lang(LANGS, bits as usize >> 6),
        numeric: bits & 2 != 0,
        ignore_punctuation: bits & 1 != 0,
        case_first: CASE[(bits as usize >> 4) & 3],
        sensitivity: SENSITIVITY[(bits as usize >> 2) & 3],
    }
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    // The intrinsic constructor has an immutable prototype. No additional realm register is needed.
    let default = cx.get(args.callee(), names::PROTOTYPE)?;
    let proto = match args.new_target() {
        Some(target) if !cx.same(target, args.callee()) => {
            let value = cx.get(target, names::PROTOTYPE)?;
            if cx.is_object(value) { value } else { default }
        }
        _ => default,
    };
    let result = cx.object_with(proto, Class::Collator, 2)?;
    cx.set_slot(result, SETTINGS, cx.int(read(cx, args.get(0), args.get(1))?));
    cx.set_slot(result, BOUND, cx.undefined());
    Ok(result)
}

fn check<S: Store>(cx: &Scope<'_, S>, this: Local, method: &str) -> Result<(), Halt> {
    if !cx.is_object(this) || cx.class(this) != Class::Collator {
        return Err(wrong_receiver(cx, this, method));
    }
    Ok(())
}

fn resolved<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    check(cx, args.this(), "Intl.Collator.prototype.resolvedOptions")?;
    let bits = cx.to_int32(cx.slot(args.this(), SETTINGS)?)?;
    let options = unpack(bits);
    let result = cx.object()?;
    let put = |key: &str, value: Local| cx.create(result, cx.key(key)?, value);
    put("locale", cx.string(super::resolved_lang(LANGS, bits as usize >> 6))?)?;
    put("usage", cx.string("sort")?)?;
    put("sensitivity", cx.string(options.sensitivity)?)?;
    put("ignorePunctuation", cx.boolean(options.ignore_punctuation))?;
    put("collation", cx.string("default")?)?;
    put("numeric", cx.boolean(options.numeric))?;
    put("caseFirst", cx.string(options.case_first)?)?;
    Ok(result)
}

fn getter<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = args.this();
    check(cx, this, "get Intl.Collator.prototype.compare")?;
    let bound = cx.slot(this, BOUND)?;
    if !cx.is_undefined(bound) {
        return Ok(bound);
    }
    // Keep just the packed settings. A detached compare does not keep the receiver alive.
    let bound = cx.closure("", 2, compare::<S>, false, 1)?;
    cx.set_slot(bound, 0, cx.slot(this, SETTINGS)?);
    cx.set_slot(this, BOUND, bound);
    Ok(bound)
}

fn compare<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let bits = cx.to_int32(cx.slot(args.callee(), 0)?)?;
    order(cx, cx.to_string(args.get(0))?, cx.to_string(args.get(1))?, bits)
}

pub(crate) fn compare_with<'s, S: Store>(cx: &'s Scope<'_, S>, a: Local, b: Local, locales: Local, options: Local) -> Out<'s> {
    order(cx, a, b, read(cx, locales, options)?)
}

fn order<'s, S: Store>(cx: &'s Scope<'_, S>, a: Local, b: Local, bits: i32) -> Out<'s> {
    let (m, n) = (length(cx, a), length(cx, b));
    if m.max(n) > crate::string::LONGEST {
        return Err(Halt::Unsupported("a collation input this long"));
    }
    cx.charge(work(m).saturating_add(work(n)))?;
    let result = cx.store().with_string(cx.peek(a), |left| {
        cx.store().with_string(cx.peek(b), |right| {
            if bits & 63 == 0 && bits >> 6 < 2 {
                cx.collate("en", left, right)
            } else {
                cx.sort_compare(unpack(bits), left, right)
            }
        })
    });
    result.map(|ordering| cx.int(ordering as i32)).ok_or(Halt::Unsupported("the order of these texts"))
}
