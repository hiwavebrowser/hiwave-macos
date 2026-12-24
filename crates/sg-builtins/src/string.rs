//! `String` and `String.prototype`, but for what needs a regular expression, a locale or normalisation.
use crate::{built, constructor, create_from, element, lacking, length_of, link, members, Out};
use sg_vm::{intrinsic, symbols, Args, Attrs, Class, Halt, Local, Scope, Store};

/// More code units than this is a `RangeError`, as in the oracle.
const MAX_LENGTH: f64 = 536_870_888.0;

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.at(intrinsic::STRING_PROTO);
    // The fork's order.
    members(
        &cx,
        proto,
        &[
            built("trimStart", 0, trim_start::<S>),
            built("trimEnd", 0, trim_end::<S>),
            built("charAt", 1, char_at::<S>),
            built("charCodeAt", 1, char_code_at::<S>),
            built("codePointAt", 1, code_point_at::<S>),
            built("toString", 0, to_string::<S>),
            built("concat", 1, concat::<S>),
            built("repeat", 1, repeat::<S>),
            built("slice", 2, slice::<S>),
            built("startsWith", 1, starts_with::<S>),
            built("endsWith", 1, ends_with::<S>),
            built("includes", 1, includes::<S>),
            built("indexOf", 1, index_of::<S>),
            built("isWellFormed", 0, is_well_formed::<S>),
            built("lastIndexOf", 1, last_index_of::<S>),
            lacking("localeCompare"),
            lacking("match"),
            lacking("normalize"),
            built("padEnd", 1, pad_end::<S>),
            built("padStart", 1, pad_start::<S>),
            built("trim", 0, trim::<S>),
            built("toLowerCase", 0, to_lower_case::<S>),
            built("toUpperCase", 0, to_upper_case::<S>),
            built("toWellFormed", 0, to_well_formed::<S>),
            lacking("toLocaleLowerCase"),
            lacking("toLocaleUpperCase"),
            built("substring", 2, substring::<S>),
            built("split", 2, split::<S>),
            built("valueOf", 0, value_of::<S>),
            lacking("matchAll"),
            built("replace", 2, replace::<S>),
            built("replaceAll", 2, replace_all::<S>),
            lacking("search"),
            built("at", 1, at::<S>),
        ],
    )?;
    // The old names are the same functions.
    for (old, new) in [("trimLeft", "trimStart"), ("trimRight", "trimEnd")] {
        cx.define(proto, cx.key(old)?, cx.get(proto, cx.key(new)?)?, Attrs::HIDDEN)?;
    }
    members(
        &cx,
        proto,
        &[
            built("substr", 2, substr::<S>),
            built("anchor", 1, anchor::<S>),
            built("big", 0, big::<S>),
            built("blink", 0, blink::<S>),
            built("bold", 0, bold::<S>),
            built("fixed", 0, fixed::<S>),
            built("fontcolor", 1, fontcolor::<S>),
            built("fontsize", 1, fontsize::<S>),
            built("italics", 0, italics::<S>),
            built("link", 1, link_::<S>),
            built("small", 0, small::<S>),
            built("strike", 0, strike::<S>),
            built("sub", 0, sub::<S>),
            built("sup", 0, sup::<S>),
        ],
    )?;
    let statics = [built("raw", 1, raw::<S>), built("fromCharCode", 1, from_char_code::<S>), built("fromCodePoint", 1, from_code_point::<S>)];
    let string = constructor(&cx, "String", 1, construct::<S>, proto, &statics)?;
    link(&cx, proto, string)
}

/// Called, the argument as a string (a symbol as its description); with `new`, an object holding that.
fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let value = if args.is_empty() {
        cx.string("")?
    } else if args.new_target().is_none() && cx.is_symbol(args.get(0)) {
        let description = cx.description(args.get(0))?;
        let mut units: Vec<u16> = "Symbol(".encode_utf16().collect();
        if !cx.is_undefined(description) {
            units.extend(cx.units(description));
        }
        units.push(u16::from(b')'));
        cx.string_units(&units)?
    } else {
        cx.to_string(args.get(0))?
    };
    if args.new_target().is_none() {
        return Ok(value);
    }
    let object = create_from(cx, &args, intrinsic::STRING_PROTO, Class::String, 1)?;
    cx.set_slot(object, 0, value);
    Ok(object)
}

/// `this` as a string, which `null` and `undefined` cannot be.
fn this_units<S: Store>(cx: &Scope<'_, S>, args: &Args, what: &str) -> Result<Vec<u16>, Halt> {
    if cx.is_nullish(args.this()) {
        return Err(cx.type_error(&format!("String.prototype.{what} called on null or undefined")));
    }
    cx.to_units(args.this())
}

/// The string `this` is or holds (`ThisStringValue`).
fn this_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, what: &str) -> Out<'s> {
    let this = args.this();
    if cx.is_string(this) {
        Ok(this)
    } else if cx.is_object(this) && cx.class(this) == Class::String {
        cx.slot(this, 0)
    } else {
        Err(cx.type_error(&format!("String.prototype.{what} requires that 'this' be a String")))
    }
}

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    this_string(cx, &args, "toString")
}

fn value_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    this_string(cx, &args, "valueOf")
}

/// An argument as a position within `0..=length`.
fn clamped<S: Store>(cx: &Scope<'_, S>, value: Local, length: usize) -> Result<usize, Halt> {
    Ok(cx.to_integer(value)?.clamp(0.0, length as f64) as usize)
}

/// As `clamped`, counted from the end when negative.
fn relative<S: Store>(cx: &Scope<'_, S>, value: Local, length: usize) -> Result<usize, Halt> {
    let n = cx.to_integer(value)?;
    Ok(if n < 0.0 { (length as f64 + n).max(0.0) as usize } else { n.min(length as f64) as usize })
}

fn at<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let s = this_units(cx, &args, "at")?;
    let n = cx.to_integer(args.get(0))?;
    let k = if n < 0.0 { s.len() as f64 + n } else { n };
    if k < 0.0 || k >= s.len() as f64 {
        return Ok(cx.undefined());
    }
    cx.string_units(&s[k as usize..=k as usize])
}

/// The index an argument names, when the string has it.
fn index<S: Store>(cx: &Scope<'_, S>, value: Local, length: usize) -> Result<Option<usize>, Halt> {
    let n = cx.to_integer(value)?;
    Ok((n >= 0.0 && n < length as f64).then_some(n as usize))
}

fn char_at<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let s = this_units(cx, &args, "charAt")?;
    match index(cx, args.get(0), s.len())? {
        Some(i) => cx.string_units(&s[i..=i]),
        None => cx.string(""),
    }
}

fn char_code_at<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let s = this_units(cx, &args, "charCodeAt")?;
    Ok(match index(cx, args.get(0), s.len())? {
        Some(i) => cx.int(i32::from(s[i])),
        None => cx.number(f64::NAN),
    })
}

/// The code point that starts at `i`, and how many units it takes. A surrogate with no partner is its own.
fn code_point(s: &[u16], i: usize) -> (u32, usize) {
    let first = u32::from(s[i]);
    if (0xD800..0xDC00).contains(&first) {
        if let Some(second) = s.get(i + 1).map(|u| u32::from(*u)).filter(|u| (0xDC00..0xE000).contains(u)) {
            return (0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00), 2);
        }
    }
    (first, 1)
}

fn code_point_at<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let s = this_units(cx, &args, "codePointAt")?;
    Ok(match index(cx, args.get(0), s.len())? {
        Some(i) => cx.number(f64::from(code_point(&s, i).0)),
        None => cx.undefined(),
    })
}

/// A new string of `units`, unless it is longer than a string may be.
fn made<'s, S: Store>(cx: &'s Scope<'_, S>, units: &[u16]) -> Out<'s> {
    if units.len() as f64 > MAX_LENGTH {
        return Err(cx.range_error("Invalid string length"));
    }
    cx.string_units(units)
}

fn concat<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let mut s = this_units(cx, &args, "concat")?;
    for a in args.iter() {
        s.extend(cx.to_units(a)?);
        if s.len() as f64 > MAX_LENGTH {
            return Err(cx.range_error("Invalid string length"));
        }
    }
    made(cx, &s)
}

fn repeat<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let s = this_units(cx, &args, "repeat")?;
    let n = cx.to_integer(args.get(0))?;
    if n < 0.0 || n == f64::INFINITY {
        return Err(cx.range_error("Invalid count value"));
    }
    if n * s.len() as f64 > MAX_LENGTH {
        return Err(cx.range_error("Invalid string length"));
    }
    cx.charge((n * s.len() as f64 / 64.0) as u32)?;
    made(cx, &s.repeat(n as usize))
}

fn slice<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let s = this_units(cx, &args, "slice")?;
    let from = relative(cx, args.get(0), s.len())?;
    let to = if cx.is_undefined(args.get(1)) { s.len() } else { relative(cx, args.get(1), s.len())? };
    cx.string_units(&s[from..to.max(from)])
}

fn substring<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let s = this_units(cx, &args, "substring")?;
    let a = clamped(cx, args.get(0), s.len())?;
    let b = if cx.is_undefined(args.get(1)) { s.len() } else { clamped(cx, args.get(1), s.len())? };
    cx.string_units(&s[a.min(b)..a.max(b)])
}

fn substr<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let s = this_units(cx, &args, "substr")?;
    let from = relative(cx, args.get(0), s.len())?;
    let count = if cx.is_undefined(args.get(1)) { s.len() } else { clamped(cx, args.get(1), s.len())? };
    cx.string_units(&s[from..(from + count).min(s.len())])
}

/// Where `search` is in `s` at or after `from`.
fn find(s: &[u16], search: &[u16], from: usize) -> Option<usize> {
    if search.is_empty() {
        return (from <= s.len()).then_some(from);
    }
    if search.len() > s.len() {
        return None;
    }
    (from..=s.len() - search.len()).find(|&i| s[i] == search[0] && s[i..i + search.len()] == *search)
}

/// Whether `value` is to be taken as a regular expression (`IsRegExp`): then these functions refuse it.
fn refuse_regexp<S: Store>(cx: &Scope<'_, S>, value: Local, what: &str) -> Result<(), Halt> {
    if cx.is_object(value) {
        let matcher = cx.get(value, symbols::MATCH)?;
        if !cx.is_undefined(matcher) && cx.to_boolean(matcher) {
            return Err(cx.type_error(&format!("First argument to String.prototype.{what} must not be a regular expression")));
        }
    }
    Ok(())
}

fn index_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let s = this_units(cx, &args, "indexOf")?;
    let search = cx.to_units(args.get(0))?;
    let from = clamped(cx, args.get(1), s.len())?;
    Ok(cx.number(find(&s, &search, from).map_or(-1.0, |i| i as f64)))
}

fn last_index_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let s = this_units(cx, &args, "lastIndexOf")?;
    let search = cx.to_units(args.get(0))?;
    let position = cx.to_number(args.get(1))?;
    let from = if position.is_nan() { s.len() } else { cx.to_integer(args.get(1))?.clamp(0.0, s.len() as f64) as usize };
    if search.len() > s.len() {
        return Ok(cx.int(-1));
    }
    let last = from.min(s.len() - search.len());
    let found = (0..=last).rev().find(|&i| s[i..i + search.len()] == *search);
    Ok(cx.number(found.map_or(-1.0, |i| i as f64)))
}

fn includes<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let s = this_units(cx, &args, "includes")?;
    refuse_regexp(cx, args.get(0), "includes")?;
    let search = cx.to_units(args.get(0))?;
    let from = clamped(cx, args.get(1), s.len())?;
    Ok(cx.boolean(find(&s, &search, from).is_some()))
}

fn starts_with<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let s = this_units(cx, &args, "startsWith")?;
    refuse_regexp(cx, args.get(0), "startsWith")?;
    let search = cx.to_units(args.get(0))?;
    let from = clamped(cx, args.get(1), s.len())?;
    Ok(cx.boolean(s[from..].starts_with(&search)))
}

fn ends_with<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let s = this_units(cx, &args, "endsWith")?;
    refuse_regexp(cx, args.get(0), "endsWith")?;
    let search = cx.to_units(args.get(0))?;
    let end = if cx.is_undefined(args.get(1)) { s.len() } else { clamped(cx, args.get(1), s.len())? };
    Ok(cx.boolean(s[..end].ends_with(&search)))
}

fn pad<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>, what: &str, at_start: bool) -> Out<'s> {
    let s = this_units(cx, &args, what)?;
    let wanted = cx.to_length(args.get(0))? as f64;
    if wanted <= s.len() as f64 {
        return cx.string_units(&s);
    }
    let fill = if cx.is_undefined(args.get(1)) { vec![u16::from(b' ')] } else { cx.to_units(args.get(1))? };
    if fill.is_empty() {
        return cx.string_units(&s);
    }
    if wanted > MAX_LENGTH {
        return Err(cx.range_error("Invalid string length"));
    }
    let count = wanted as usize - s.len();
    cx.charge((count / 64) as u32)?;
    let padding: Vec<u16> = fill.iter().copied().cycle().take(count).collect();
    let all = if at_start { [padding, s].concat() } else { [s, padding].concat() };
    cx.string_units(&all)
}

fn pad_start<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    pad(cx, args, "padStart", true)
}

fn pad_end<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    pad(cx, args, "padEnd", false)
}

/// `WhiteSpace` and `LineTerminator`.
fn is_space(unit: u16) -> bool {
    matches!(unit, 0x09..=0x0D | 0x20 | 0xA0 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000 | 0xFEFF)
}

fn trimmed<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>, what: &str, start: bool, end: bool) -> Out<'s> {
    let s = this_units(cx, &args, what)?;
    let from = if start { s.iter().position(|u| !is_space(*u)).unwrap_or(s.len()) } else { 0 };
    let to = if end { s.iter().rposition(|u| !is_space(*u)).map_or(from, |i| i + 1) } else { s.len() };
    cx.string_units(&s[from..to.max(from)])
}

fn trim<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    trimmed(cx, args, "trim", true, true)
}

fn trim_start<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    trimmed(cx, args, "trimStart", true, false)
}

fn trim_end<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    trimmed(cx, args, "trimEnd", false, true)
}

/// Applies `map` to each run of `s` that is well-formed text; a surrogate with no partner stays as it is.
fn mapped(s: &[u16], map: impl Fn(&str) -> String) -> Vec<u16> {
    let mut out = Vec::with_capacity(s.len());
    let mut run = String::new();
    for decoded in char::decode_utf16(s.iter().copied()) {
        match decoded {
            Ok(c) => run.push(c),
            Err(e) => {
                out.extend(map(&run).encode_utf16());
                run.clear();
                out.push(e.unpaired_surrogate());
            }
        }
    }
    out.extend(map(&run).encode_utf16());
    out
}

fn to_lower_case<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let s = this_units(cx, &args, "toLowerCase")?;
    made(cx, &mapped(&s, str::to_lowercase))
}

fn to_upper_case<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let s = this_units(cx, &args, "toUpperCase")?;
    made(cx, &mapped(&s, str::to_uppercase))
}

fn is_well_formed<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let s = this_units(cx, &args, "isWellFormed")?;
    Ok(cx.boolean(char::decode_utf16(s.iter().copied()).all(|c| c.is_ok())))
}

fn to_well_formed<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let s = this_units(cx, &args, "toWellFormed")?;
    let fixed: String = char::decode_utf16(s.iter().copied()).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect();
    cx.string_units(&fixed.encode_utf16().collect::<Vec<u16>>())
}

/// The function `value` has under `key`, when it has one (`GetMethod`).
fn method_of<'s, S: Store>(cx: &'s Scope<'_, S>, value: Local<'s>, key: sg_vm::Key, what: &str) -> Result<Option<Local<'s>>, Halt> {
    let method = cx.get(value, key)?;
    if cx.is_nullish(method) {
        Ok(None)
    } else if cx.is_callable(method) {
        Ok(Some(method))
    } else {
        Err(cx.type_error(&format!("{what} is not a function")))
    }
}

fn split<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if cx.is_nullish(args.this()) {
        return Err(cx.type_error("String.prototype.split called on null or undefined"));
    }
    let (separator, limit) = (args.get(0), args.get(1));
    if !cx.is_nullish(separator) {
        if let Some(splitter) = method_of(cx, separator, symbols::SPLIT, "Symbol.split")? {
            return cx.call(splitter, separator, &[args.this(), limit]);
        }
    }
    let s = cx.to_units(args.this())?;
    let limit = if cx.is_undefined(limit) { u32::MAX } else { cx.to_uint32(limit)? } as usize;
    let by = cx.to_units(separator)?;
    let array = cx.array()?;
    let count = std::cell::Cell::new(0usize);
    let push = |piece: &[u16]| -> Result<(), Halt> {
        let each = cx.child();
        each.charge(1)?;
        each.define(array, element(&each, count.get() as u64)?, each.string_units(piece)?, Attrs::DATA)?;
        count.set(count.get() + 1);
        Ok(())
    };
    if limit == 0 {
        return Ok(array);
    }
    if cx.is_undefined(separator) {
        push(&s)?;
    } else if by.is_empty() {
        for unit in s.iter().take(limit) {
            push(&[*unit])?;
        }
    } else {
        let mut from = 0;
        while let Some(i) = find(&s, &by, from) {
            push(&s[from..i])?;
            if count.get() >= limit {
                return Ok(array);
            }
            from = i + by.len();
        }
        push(&s[from..])?;
    }
    Ok(array)
}

/// What replaces a match of a string, which has no captures (`GetSubstitution`).
fn substitution(template: &[u16], s: &[u16], matched: &[u16], position: usize, out: &mut Vec<u16>) {
    let dollar = u16::from(b'$');
    let mut i = 0;
    while i < template.len() {
        let unit = template[i];
        let next = template.get(i + 1).copied();
        if unit != dollar || next.is_none() {
            out.push(unit);
            i += 1;
            continue;
        }
        match next.and_then(|n| u8::try_from(n).ok()) {
            Some(b'$') => out.push(dollar),
            Some(b'&') => out.extend(matched),
            Some(b'`') => out.extend(&s[..position]),
            Some(b'\'') => out.extend(&s[(position + matched.len()).min(s.len())..]),
            _ => {
                out.push(dollar);
                i += 1;
                continue;
            }
        }
        i += 2;
    }
}

fn replace_with<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>, all: bool) -> Out<'s> {
    let what = if all { "replaceAll" } else { "replace" };
    if cx.is_nullish(args.this()) {
        return Err(cx.type_error(&format!("String.prototype.{what} called on null or undefined")));
    }
    let (search, replacement) = (args.get(0), args.get(1));
    if !cx.is_nullish(search) {
        if all && cx.is_object(search) {
            let matcher = cx.get(search, symbols::MATCH)?;
            if !cx.is_undefined(matcher) && cx.to_boolean(matcher) {
                let flags = cx.get_named(search, "flags")?;
                if cx.is_nullish(flags) || !cx.to_units(flags)?.contains(&u16::from(b'g')) {
                    return Err(cx.type_error("replaceAll must be called with a global RegExp"));
                }
            }
        }
        if let Some(replacer) = method_of(cx, search, symbols::REPLACE, "Symbol.replace")? {
            return cx.call(replacer, search, &[args.this(), replacement]);
        }
    }
    let s = cx.to_units(args.this())?;
    let search = cx.to_units(search)?;
    let template = if cx.is_callable(replacement) { None } else { Some(cx.to_units(replacement)?) };
    let step = search.len().max(1);
    let mut positions = Vec::new();
    let mut from = 0;
    while let Some(i) = find(&s, &search, from) {
        positions.push(i);
        from = i + step;
        if !all {
            break;
        }
    }
    let mut out = Vec::new();
    let mut end = 0;
    for position in positions {
        let each = cx.child();
        each.charge(1)?;
        out.extend(&s[end..position]);
        match &template {
            Some(template) => substitution(template, &s, &search, position, &mut out),
            None => {
                let arguments = [each.string_units(&search)?, each.number(position as f64), each.string_units(&s)?];
                let result = each.call(replacement, each.undefined(), &arguments)?;
                out.extend(each.to_units(result)?);
            }
        }
        end = position + search.len();
        if out.len() as f64 > MAX_LENGTH {
            return Err(cx.range_error("Invalid string length"));
        }
    }
    out.extend(&s[end.min(s.len())..]);
    made(cx, &out)
}

fn replace<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    replace_with(cx, args, false)
}

fn replace_all<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    replace_with(cx, args, true)
}

/// `<tag attribute="value">this</tag>` (`CreateHTML`).
fn html<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>, what: &str, tag: &str, attribute: Option<&str>) -> Out<'s> {
    let s = this_units(cx, &args, what)?;
    let mut out: Vec<u16> = format!("<{tag}").encode_utf16().collect();
    if let Some(attribute) = attribute {
        out.extend(format!(" {attribute}=\"").encode_utf16());
        for unit in cx.to_units(args.get(0))? {
            if unit == u16::from(b'"') {
                out.extend("&quot;".encode_utf16());
            } else {
                out.push(unit);
            }
        }
        out.push(u16::from(b'"'));
    }
    out.push(u16::from(b'>'));
    out.extend(s);
    out.extend(format!("</{tag}>").encode_utf16());
    made(cx, &out)
}

macro_rules! html_functions {
    ($($function:ident: $name:literal, $tag:literal, $attribute:expr;)*) => {$(
        fn $function<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
            html(cx, args, $name, $tag, $attribute)
        }
    )*};
}

html_functions! {
    anchor: "anchor", "a", Some("name");
    big: "big", "big", None;
    blink: "blink", "blink", None;
    bold: "bold", "b", None;
    fixed: "fixed", "tt", None;
    fontcolor: "fontcolor", "font", Some("color");
    fontsize: "fontsize", "font", Some("size");
    italics: "italics", "i", None;
    link_: "link", "a", Some("href");
    small: "small", "small", None;
    strike: "strike", "strike", None;
    sub: "sub", "sub", None;
    sup: "sup", "sup", None;
}

fn from_char_code<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let mut units = Vec::with_capacity(args.len());
    for a in args.iter() {
        units.push(cx.to_uint32(a)? as u16);
    }
    cx.string_units(&units)
}

fn from_code_point<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let mut units = Vec::with_capacity(args.len());
    for a in args.iter() {
        let n = cx.to_number(a)?;
        if n.fract() != 0.0 || !(0.0..=1_114_111.0).contains(&n) {
            return Err(cx.range_error("Invalid code point"));
        }
        let point = n as u32;
        if point < 0x10000 {
            units.push(point as u16);
        } else {
            units.extend([0xD800 + ((point - 0x10000) >> 10) as u16, 0xDC00 + ((point - 0x10000) & 0x3FF) as u16]);
        }
    }
    cx.string_units(&units)
}

/// `String.raw`: the template's raw strings, with the substitutions between them.
fn raw<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let cooked = cx.to_object(args.get(0))?;
    let literals = cx.to_object(cx.get_named(cooked, "raw")?)?;
    let count = length_of(cx, literals)?;
    let mut out = Vec::new();
    for i in 0..count {
        let each = cx.child();
        each.charge(1)?;
        out.extend(each.to_units(each.get(literals, element(&each, i)?)?)?);
        if i + 1 < count && (i as usize) + 1 < args.len() {
            out.extend(each.to_units(args.get(i as usize + 1))?);
        }
        if out.len() as f64 > MAX_LENGTH {
            return Err(cx.range_error("Invalid string length"));
        }
    }
    made(cx, &out)
}
