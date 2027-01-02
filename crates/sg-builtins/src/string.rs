//! `String` and `String.prototype`.
//!
//! `this` stays the rooted string it is: a method reads its units where the store has them ([`text`]), gives the same
//! string back where nothing changes, and fills a new one once, its length known. What needs data that is not here
//! stops the program: what a regular expression does with a string, `normalize` past where nothing can change, and a locale's own rules.
mod case;
pub(crate) mod search;
pub(crate) mod text;

use crate::iterator::{result, wrong_receiver};
use crate::message::{tell, wrong_method, wrong_value, Part};
use crate::regexp::is_regexp;
use crate::{built, constructor, create_from, element, kept, length_of, link, members, Out};
use sg_vm::{intrinsic, names, number_to_string, Args, Attrs, Class, ErrorKind, Halt, Key, Kind, Local, Scope, Store};
use text::{each, fill, length, lend, too_long, unit, work, Filler, Lent, Unit, MAX_LENGTH};

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.at(intrinsic::STRING_PROTO);
    let statics = [built("fromCharCode", 1, from_char_code::<S>), built("fromCodePoint", 1, from_code_point::<S>), built("raw", 1, raw::<S>)];
    let string = constructor(&cx, "String", 1, construct::<S>, proto, &statics)?;
    link(&cx, proto, string)?;
    let to_start = [
        built("anchor", 1, anchor::<S>),
        built("at", 1, at::<S>),
        built("big", 0, big::<S>),
        built("blink", 0, blink::<S>),
        built("bold", 0, bold::<S>),
        built("charAt", 1, char_at::<S>),
        built("charCodeAt", 1, char_code_at::<S>),
        built("codePointAt", 1, code_point_at::<S>),
        built("concat", 1, concat::<S>),
        built("endsWith", 1, ends_with::<S>),
        built("fontcolor", 1, fontcolor::<S>),
        built("fontsize", 1, fontsize::<S>),
        built("fixed", 0, fixed::<S>),
        built("includes", 1, includes::<S>),
        built("indexOf", 1, index_of::<S>),
        built("isWellFormed", 0, is_well_formed::<S>),
        built("italics", 0, italics::<S>),
        built("lastIndexOf", 1, last_index_of::<S>),
        built("link", 1, link_to::<S>),
        built("localeCompare", 1, locale_compare::<S>),
        built("match", 1, match_::<S>),
        built("matchAll", 1, match_all::<S>),
        built("normalize", 0, normalize::<S>),
        built("padEnd", 1, pad_end::<S>),
        built("padStart", 1, pad_start::<S>),
        built("repeat", 1, repeat::<S>),
        built("replace", 2, replace::<S>),
        built("replaceAll", 2, replace_all::<S>),
        built("search", 1, search_::<S>),
        built("slice", 2, slice::<S>),
        built("small", 0, small::<S>),
        built("split", 2, split::<S>),
        built("strike", 0, strike::<S>),
        built("sub", 0, sub::<S>),
        built("substr", 2, substr::<S>),
        built("substring", 2, substring::<S>),
        built("sup", 0, sup::<S>),
        built("startsWith", 1, starts_with::<S>),
        built("toString", 0, to_string::<S>),
        built("toWellFormed", 0, to_well_formed::<S>),
        built("trim", 0, trim::<S>),
        built("trimStart", 0, trim_start::<S>),
    ];
    members(&cx, proto, &to_start)?;
    // The two older names are for the same functions.
    cx.define(proto, cx.key("trimLeft")?, cx.get_named(proto, "trimStart")?, Attrs::HIDDEN)?;
    members(&cx, proto, &[built("trimEnd", 0, trim_end::<S>)])?;
    cx.define(proto, cx.key("trimRight")?, cx.get_named(proto, "trimEnd")?, Attrs::HIDDEN)?;
    let rest = [
        built("toLocaleLowerCase", 0, to_locale_lower_case::<S>),
        built("toLocaleUpperCase", 0, to_locale_upper_case::<S>),
        built("toLowerCase", 0, to_lower_case::<S>),
        built("toUpperCase", 0, to_upper_case::<S>),
        built("valueOf", 0, value_of::<S>),
    ];
    members(&cx, proto, &rest)?;
    cx.define(proto, Key::ITERATOR, cx.function("[Symbol.iterator]", 0, iterator::<S>)?, Attrs::HIDDEN)?;
    let iterator_proto = cx.object_with(cx.at(kept::ITERATOR_PROTO), Class::Ordinary, 0)?;
    cx.keep(kept::STRING, iterator_proto);
    cx.method(iterator_proto, "next", 0, next::<S>)?;
    cx.define(iterator_proto, Key::TO_STRING_TAG, cx.string("String Iterator")?, Attrs::CONFIGURABLE)
}

// ---- what the methods share ----

/// `this`, unless it is `undefined` or `null`, before anything looks at an argument.
fn coercible<'s, S: Store>(cx: &Scope<'_, S>, args: &Args<'s>, name: &str) -> Out<'s> {
    if cx.is_nullish(args.this()) {
        return Err(cx.type_error(&format!("String.prototype.{name} called on null or undefined")));
    }
    Ok(args.this())
}

/// `this` as a string.
fn this_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, name: &str) -> Out<'s> {
    cx.to_string(coercible(cx, args, name)?)
}

/// The place in a text of `len` units that an integer names, held to the text.
fn held(place: f64, len: usize) -> usize {
    place.clamp(0.0, len as f64) as usize
}

/// An argument that counts from the end where it is negative; `missing` where it is `undefined`.
fn relative<S: Store>(cx: &Scope<'_, S>, place: Local, len: usize, missing: usize) -> Result<usize, Halt> {
    if cx.is_undefined(place) {
        return Ok(missing);
    }
    let place = cx.to_integer(place)?;
    Ok(held(if place < 0.0 { place + len as f64 } else { place }, len))
}

/// The index an integer is in a text of `len` units.
fn index(place: f64, len: usize) -> Option<usize> {
    (place >= 0.0 && place < len as f64).then_some(place as usize)
}

/// A length or a place as a value. Either is below 2^31.
fn count<'s, S: Store>(cx: &'s Scope<'_, S>, n: usize) -> Local<'s> {
    cx.number(n as f64)
}

/// The units `from..to` of `text`: the string itself when that is all of it.
pub(crate) fn cut<'s, S: Store>(cx: &'s Scope<'_, S>, text: Local<'s>, from: usize, to: usize) -> Out<'s> {
    if from == 0 && to == length(cx, text) {
        return Ok(text);
    }
    let wide = lend(cx, text, |t| t.wide());
    fill(cx, to.saturating_sub(from), wide, |out| {
        lend(cx, text, |t| out.put(t.cut(from, to)));
        Ok(())
    })
}

/// A part of a string to be made.
#[derive(Clone, Copy)]
enum Piece<'s> {
    Ascii(&'static [u8]),
    Of(Local<'s>),
    /// The string with `&quot;` for each `"`.
    Quoted(Local<'s>),
}

const QUOTE: &[u8] = b"&quot;";

/// The pieces, one after the other.
fn join<'s, S: Store>(cx: &'s Scope<'_, S>, pieces: &[Piece<'s>]) -> Out<'s> {
    let (mut len, mut wide) = (0, false);
    for piece in pieces {
        cx.charge(1)?;
        len += match *piece {
            Piece::Ascii(text) => text.len(),
            Piece::Of(text) => {
                wide |= lend(cx, text, |t| t.wide());
                length(cx, text)
            }
            Piece::Quoted(text) => {
                cx.charge(work(length(cx, text)))?;
                wide |= lend(cx, text, |t| t.wide());
                let quotes = lend(cx, text, |t| each!(t, units => units.iter().filter(|u| u.unit() == 34).count()));
                length(cx, text) + quotes * (QUOTE.len() - 1)
            }
        };
        if len > MAX_LENGTH {
            return Err(too_long(cx));
        }
    }
    // One that is all there is, the others being empty.
    for piece in pieces {
        if let Piece::Of(text) = *piece {
            if length(cx, text) == len {
                return Ok(text);
            }
        }
    }
    fill(cx, len, wide, |out| {
        for piece in pieces {
            match *piece {
                Piece::Ascii(text) => out.put(Lent::One(text)),
                Piece::Of(text) => lend(cx, text, |t| out.put(t)),
                Piece::Quoted(text) => lend(cx, text, |t| {
                    (0..t.len()).for_each(|i| match t.at(i) {
                        34 => out.put(Lent::One(QUOTE)),
                        other => out.push(other),
                    });
                }),
            }
        }
        Ok(())
    })
}

/// Strings gathered in an array, for as many as there are, to be put together at the end.
pub(crate) struct Gathered<'s> {
    list: Local<'s>,
    count: u32,
    len: usize,
    wide: bool,
}

impl<'s> Gathered<'s> {
    pub(crate) fn new<S: Store>(cx: &'s Scope<'_, S>) -> Result<Self, Halt> {
        Ok(Gathered { list: cx.array()?, count: 0, len: 0, wide: false })
    }

    pub(crate) fn push<S: Store>(&mut self, cx: &Scope<'_, S>, text: Local) -> Result<(), Halt> {
        let len = length(cx, text);
        if len == 0 {
            return Ok(());
        }
        self.len += len;
        if self.len > MAX_LENGTH {
            return Err(too_long(cx));
        }
        self.wide |= lend(cx, text, |t| t.wide());
        cx.define(self.list, Key::Index(self.count), text, Attrs::DATA)?;
        self.count += 1;
        Ok(())
    }

    pub(crate) fn finish<S: Store>(self, cx: &'s Scope<'_, S>) -> Out<'s> {
        fill(cx, self.len, self.wide, |out| {
            for i in 0..self.count {
                let each = cx.child();
                each.charge(1)?;
                let text = each.get(self.list, Key::Index(i))?;
                lend(&each, text, |t| out.put(t));
            }
            Ok(())
        })
    }
}

// ---- `String` ----

/// Called, the argument as a string, where a symbol has its description; with `new`, an object holding the string.
fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let value = args.get(0);
    if args.new_target().is_none() && cx.kind(value) == Kind::Symbol {
        let description = cx.symbol_description(value)?;
        let description = if cx.is_undefined(description) { Piece::Ascii(b"") } else { Piece::Of(description) };
        return join(cx, &[Piece::Ascii(b"Symbol("), description, Piece::Ascii(b")")]);
    }
    let text = if args.is_empty() { cx.key_value(names::EMPTY)? } else { cx.to_string(value)? };
    if args.new_target().is_none() {
        return Ok(text);
    }
    let object = create_from(cx, &args, intrinsic::STRING_PROTO, Class::String, 1)?;
    cx.set_slot(object, 0, text);
    Ok(object)
}

fn from_char_code<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let mut codes = Vec::with_capacity(args.len());
    for code in args.iter() {
        codes.push(cx.to_int32(code)? as u16);
    }
    of_units(cx, &codes)
}

fn from_code_point<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let mut units = Vec::with_capacity(args.len());
    for value in args.iter() {
        let n = cx.to_number(value)?;
        if !(n.trunc() == n && (0.0..=1_114_111.0).contains(&n)) {
            return Err(cx.range_error(&format!("Invalid code point {}", number_to_string(n))));
        }
        match char::from_u32(n as u32) {
            Some(c) => units.extend_from_slice(c.encode_utf16(&mut [0; 2])),
            // Half a pair, which is one unit.
            None => units.push(n as u16),
        }
    }
    of_units(cx, &units)
}

fn of_units<'s, S: Store>(cx: &'s Scope<'_, S>, units: &[u16]) -> Out<'s> {
    fill(cx, units.len(), units.iter().any(|u| *u > 255), |out| {
        out.put(Lent::Two(units));
        Ok(())
    })
}

/// `String.raw`: a template's parts as they were written, with the arguments between them.
fn raw<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let template = cx.to_object(args.get(0))?;
    let parts = cx.to_object(cx.get_named(template, "raw")?)?;
    let len = length_of(cx, parts)?;
    let mut made = Gathered::new(cx)?;
    for i in 0..len {
        let each = cx.child();
        each.charge(1)?;
        made.push(&each, each.to_string(each.get(parts, element(&each, i)?)?)?)?;
        // Argument 0 is the template.
        if i + 1 < len && i + 1 < args.len() as u64 {
            made.push(&each, each.to_string(args.get(i as usize + 1))?)?;
        }
    }
    made.finish(cx)
}

/// The string `this` is or holds (`ThisStringValue`).
fn this_value<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, name: &str) -> Out<'s> {
    let this = args.this();
    if cx.is_string(this) {
        Ok(this)
    } else if cx.is_object(this) && cx.class(this) == Class::String {
        cx.slot(this, 0)
    } else {
        Err(cx.type_error(&format!("String.prototype.{name} requires that 'this' be a String")))
    }
}

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    this_value(cx, &args, "toString")
}

fn value_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    this_value(cx, &args, "valueOf")
}

// ---- one character ----

/// `this`, and the index the first argument is in it.
fn place<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, name: &str) -> Result<(Local<'s>, Option<usize>), Halt> {
    let text = this_string(cx, args, name)?;
    let place = cx.to_integer(args.get(0))?;
    Ok((text, index(place, length(cx, text))))
}

fn char_at<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    match place(cx, &args, "charAt")? {
        (text, Some(i)) => cut(cx, text, i, i + 1),
        _ => cx.key_value(names::EMPTY),
    }
}

fn char_code_at<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(match place(cx, &args, "charCodeAt")? {
        (text, Some(i)) => cx.int(i32::from(unit(cx, text, i))),
        _ => cx.number(f64::NAN),
    })
}

/// The units from `i` that are one character: two where they are a pair.
fn character<S: Store>(cx: &Scope<'_, S>, text: Local, i: usize) -> (u32, usize) {
    let first = unit(cx, text, i);
    if (0xD800..0xDC00).contains(&first) && i + 1 < length(cx, text) {
        let second = unit(cx, text, i + 1);
        if (0xDC00..0xE000).contains(&second) {
            return (0x10000 + ((u32::from(first) - 0xD800) << 10) + (u32::from(second) - 0xDC00), 2);
        }
    }
    (u32::from(first), 1)
}

fn code_point_at<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(match place(cx, &args, "codePointAt")? {
        (text, Some(i)) => cx.int(character(cx, text, i).0 as i32),
        _ => cx.undefined(),
    })
}

fn at<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let text = this_string(cx, &args, "at")?;
    let len = length(cx, text);
    let place = cx.to_integer(args.get(0))?;
    match index(if place < 0.0 { place + len as f64 } else { place }, len) {
        Some(i) => cut(cx, text, i, i + 1),
        None => Ok(cx.undefined()),
    }
}

/// `String.prototype[Symbol.iterator]`. The iterator's slot 0 is the string, `undefined` once it is finished; slot 1
/// is where the next character starts.
fn iterator<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if cx.is_nullish(args.this()) {
        return Err(cx.type_error("String.prototype[Symbol.iterator] called on null or undefined"));
    }
    let text = cx.to_string(args.this())?;
    let iterator = cx.object_with(cx.at(kept::STRING), Class::StringIterator, 2)?;
    cx.set_slot(iterator, 0, text);
    cx.set_slot(iterator, 1, cx.int(0));
    Ok(iterator)
}

fn next<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = args.this();
    if !cx.is_object(this) || cx.class(this) != Class::StringIterator {
        return Err(wrong_receiver(cx, this, "String Iterator.prototype.next"));
    }
    let text = cx.slot(this, 0)?;
    if cx.is_undefined(text) {
        return result(cx, cx.undefined(), true);
    }
    let i = cx.to_uint32(cx.slot(this, 1)?)? as usize;
    if i >= length(cx, text) {
        cx.set_slot(this, 0, cx.undefined());
        return result(cx, cx.undefined(), true);
    }
    let end = i + character(cx, text, i).1;
    let value = cut(cx, text, i, end)?;
    cx.set_slot(this, 1, count(cx, end));
    result(cx, value, false)
}

// ---- a part ----

fn slice<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let text = this_string(cx, &args, "slice")?;
    let len = length(cx, text);
    let from = relative(cx, args.get(0), len, 0)?;
    let to = relative(cx, args.get(1), len, len)?;
    cut(cx, text, from, to.max(from))
}

fn substring<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let text = this_string(cx, &args, "substring")?;
    let len = length(cx, text);
    let from = held(cx.to_integer(args.get(0))?, len);
    let to = if cx.is_undefined(args.get(1)) { len } else { held(cx.to_integer(args.get(1))?, len) };
    cut(cx, text, from.min(to), from.max(to))
}

fn substr<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let text = this_string(cx, &args, "substr")?;
    let len = length(cx, text);
    let from = relative(cx, args.get(0), len, 0)?;
    let units = if cx.is_undefined(args.get(1)) { len - from } else { held(cx.to_integer(args.get(1))?, len - from) };
    cut(cx, text, from, from + units)
}

/// White space and line ends, as the language has them. All are single units.
fn is_space(unit: u16) -> bool {
    char::from_u32(u32::from(unit)).is_some_and(sg_vm::is_space)
}

fn trimmed<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, name: &str, start: bool, end: bool) -> Out<'s> {
    let text = this_string(cx, args, name)?;
    let (from, to) = lend(cx, text, |t| {
        let (mut from, mut to) = (0, t.len());
        while start && from < to && is_space(t.at(from)) {
            from += 1;
        }
        while end && from < to && is_space(t.at(to - 1)) {
            to -= 1;
        }
        (from, to)
    });
    cx.charge(work(length(cx, text) - (to - from)))?;
    cut(cx, text, from, to)
}

fn trim<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    trimmed(cx, &args, "trim", true, true)
}

/// V8's errors have the older name.
fn trim_start<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    trimmed(cx, &args, "trimLeft", true, false)
}

fn trim_end<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    trimmed(cx, &args, "trimRight", false, true)
}

// ---- more of it ----

fn concat<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let mut pieces = Vec::with_capacity(args.len() + 1);
    let text = this_string(cx, &args, "concat")?;
    pieces.push(Piece::Of(text));
    let mut len = length(cx, text);
    for value in args.iter() {
        let text = cx.to_string(value)?;
        pieces.push(Piece::Of(text));
        len += length(cx, text);
        // As V8, which adds one after the other: the next argument is not looked at.
        if len > MAX_LENGTH {
            return Err(too_long(cx));
        }
    }
    join(cx, &pieces)
}

fn repeat<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let text = this_string(cx, &args, "repeat")?;
    let times = cx.to_integer(args.get(0))?;
    if !(0.0..f64::INFINITY).contains(&times) {
        return Err(tell(cx, ErrorKind::Range, &[Part::Text("Invalid count value: "), Part::Value(args.get(0))]));
    }
    let len = length(cx, text);
    if times == 1.0 {
        return Ok(text);
    }
    if len as f64 * times > MAX_LENGTH as f64 {
        return Err(too_long(cx));
    }
    let len = len * times as usize;
    fill(cx, len, lend(cx, text, |t| t.wide()), |out| {
        lend(cx, text, |t| out.cycle(t, len));
        Ok(())
    })
}

fn padded<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, name: &str, start: bool) -> Out<'s> {
    let text = this_string(cx, args, name)?;
    let len = length(cx, text);
    let wanted = cx.to_length(args.get(0))?;
    if wanted <= len as u64 {
        return Ok(text);
    }
    let filler = if cx.is_undefined(args.get(1)) { cx.string(" ")? } else { cx.to_string(args.get(1))? };
    if length(cx, filler) == 0 {
        return Ok(text);
    }
    if wanted > MAX_LENGTH as u64 {
        return Err(too_long(cx));
    }
    let wanted = wanted as usize;
    let wide = lend(cx, text, |t| t.wide()) || lend(cx, filler, |t| t.wide());
    fill(cx, wanted, wide, |out| {
        if !start {
            lend(cx, text, |t| out.put(t));
        }
        lend(cx, filler, |t| out.cycle(t, wanted - len));
        if start {
            lend(cx, text, |t| out.put(t));
        }
        Ok(())
    })
}

fn pad_start<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    padded(cx, &args, "padStart", true)
}

fn pad_end<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    padded(cx, &args, "padEnd", false)
}

// ---- looking for a string ----

/// The first place at or after `from` where `needle` is in `text`.
fn find<S: Store>(cx: &Scope<'_, S>, text: Local, needle: Local, from: usize) -> Result<Option<usize>, Halt> {
    lend(cx, text, |t| lend(cx, needle, |n| search::first(cx, t, n, from)))
}

fn found<'s, S: Store>(cx: &'s Scope<'_, S>, at: Option<usize>) -> Local<'s> {
    at.map_or(cx.int(-1), |at| count(cx, at))
}

fn index_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let text = this_string(cx, &args, "indexOf")?;
    let needle = cx.to_string(args.get(0))?;
    let from = held(cx.to_integer(args.get(1))?, length(cx, text));
    Ok(found(cx, find(cx, text, needle, from)?))
}

fn last_index_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let text = this_string(cx, &args, "lastIndexOf")?;
    let needle = cx.to_string(args.get(0))?;
    let from = cx.to_number(args.get(1))?;
    let from = if from.is_nan() { usize::MAX } else { held(from, length(cx, text)) };
    Ok(found(cx, lend(cx, text, |t| lend(cx, needle, |n| search::last(cx, t, n, from)))?))
}

/// `this` and the string to look for, for the three that refuse a regular expression.
fn sought<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, name: &str) -> Result<(Local<'s>, Local<'s>), Halt> {
    let text = this_string(cx, args, name)?;
    if is_regexp(cx, args.get(0))? {
        return Err(cx.type_error(&format!("First argument to String.prototype.{name} must not be a regular expression")));
    }
    Ok((text, cx.to_string(args.get(0))?))
}

fn includes<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (text, needle) = sought(cx, &args, "includes")?;
    let from = held(cx.to_integer(args.get(1))?, length(cx, text));
    Ok(cx.boolean(find(cx, text, needle, from)?.is_some()))
}

/// Whether `needle` is in `text` at `at`.
fn is_at<S: Store>(cx: &Scope<'_, S>, text: Local, needle: Local, at: usize) -> bool {
    let end = at + length(cx, needle);
    end <= length(cx, text) && lend(cx, text, |t| lend(cx, needle, |n| t.cut(at, end).same(n)))
}

fn starts_with<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (text, needle) = sought(cx, &args, "startsWith")?;
    let from = held(cx.to_integer(args.get(1))?, length(cx, text));
    cx.charge(work(length(cx, needle)))?;
    Ok(cx.boolean(is_at(cx, text, needle, from)))
}

fn ends_with<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (text, needle) = sought(cx, &args, "endsWith")?;
    let len = length(cx, text);
    let end = if cx.is_undefined(args.get(1)) { len } else { held(cx.to_integer(args.get(1))?, len) };
    cx.charge(work(length(cx, needle)))?;
    Ok(cx.boolean(end.checked_sub(length(cx, needle)).is_some_and(|from| is_at(cx, text, needle, from))))
}

// ---- what an argument may do itself ----

/// `object[key]`, a method that takes over from `String`'s own; `None` where it is `undefined` or `null`. `quoting` is
/// which of V8's two texts the error for any other value has.
fn method_of<'s, S: Store>(cx: &'s Scope<'_, S>, object: Local, key: Key, quoting: bool) -> Result<Option<Local<'s>>, Halt> {
    let method = cx.get(object, key)?;
    if cx.is_nullish(method) {
        return Ok(None);
    }
    if cx.is_callable(method) {
        return Ok(Some(method));
    }
    Err(if quoting { wrong_method(cx, method, key, object) } else { wrong_value(cx, method, " is not a function") })
}

/// `replaceAll` and `matchAll` want a regular expression that is global.
fn global_only<S: Store>(cx: &Scope<'_, S>, pattern: Local, name: &str) -> Result<(), Halt> {
    let scope = cx.child();
    if !is_regexp(&scope, pattern)? {
        return Ok(());
    }
    let flags = scope.get_named(pattern, "flags")?;
    if scope.is_nullish(flags) {
        return Err(scope.type_error(&if name == "matchAll" {
            "The .flags property of the argument to String.prototype.matchAll cannot be null or undefined".to_owned()
        } else {
            format!("String.prototype.{name} called on null or undefined")
        }));
    }
    let flags = scope.to_string(flags)?;
    if lend(&scope, flags, |t| t.all(|u| u != u16::from(b'g'))) {
        return Err(scope.type_error(&format!("String.prototype.{name} called with a non-global RegExp argument")));
    }
    Ok(())
}

/// `match`, `matchAll` and `search`: an object's own method, or a regular expression made of the argument.
fn by_pattern<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, name: &str, key: Key) -> Out<'s> {
    let (this, pattern) = (coercible(cx, args, name)?, args.get(0));
    if cx.is_object(pattern) {
        if name == "matchAll" {
            global_only(cx, pattern, name)?;
        }
        if let Some(method) = method_of(cx, pattern, key, name != "matchAll")? {
            return cx.call(method, pattern, &[this]);
        }
    }
    let text = cx.to_string(this)?;
    crate::regexp::by_pattern(cx, text, pattern, key, name == "matchAll")
}

fn match_<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    by_pattern(cx, &args, "match", Key::MATCH)
}

fn match_all<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    by_pattern(cx, &args, "matchAll", Key::MATCH_ALL)
}

fn search_<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    by_pattern(cx, &args, "search", Key::SEARCH)
}

// ---- split and replace ----

fn split<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (this, separator, limit) = (coercible(cx, &args, "split")?, args.get(0), args.get(1));
    if cx.is_object(separator) {
        if let Some(method) = method_of(cx, separator, Key::SPLIT, false)? {
            return cx.call(method, separator, &[this, limit]);
        }
    }
    let text = cx.to_string(this)?;
    let limit = if cx.is_undefined(limit) { u32::MAX } else { cx.to_uint32(limit)? };
    let by = cx.to_string(separator)?;
    let pieces = cx.array()?;
    if limit == 0 {
        return Ok(pieces);
    }
    let put = |scope: &Scope<'_, S>, n: u32, piece: Local| scope.define(pieces, Key::Index(n), piece, Attrs::DATA);
    if cx.is_undefined(separator) {
        put(cx, 0, text)?;
        return Ok(pieces);
    }
    let (len, step) = (length(cx, text), length(cx, by));
    if step == 0 {
        // A piece for each unit, and none for a text that has none. No text has 2^32.
        for i in 0..limit.min(len as u32) {
            let each = cx.child();
            each.charge(1)?;
            put(&each, i, cut(&each, text, i as usize, i as usize + 1)?)?;
        }
        return Ok(pieces);
    }
    let (mut n, mut from) = (0, 0);
    while let Some(at) = find(cx, text, by, from)? {
        let each = cx.child();
        put(&each, n, cut(&each, text, from, at)?)?;
        n += 1;
        if n == limit {
            return Ok(pieces);
        }
        from = at + step;
    }
    put(cx, n, cut(cx, text, from, len)?)?;
    Ok(pieces)
}

fn replace<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    replaced(cx, &args, "replace", false)
}

fn replace_all<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    replaced(cx, &args, "replaceAll", true)
}

fn replaced<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, name: &str, all: bool) -> Out<'s> {
    let (this, pattern, by) = (coercible(cx, args, name)?, args.get(0), args.get(1));
    if cx.is_object(pattern) {
        if all {
            global_only(cx, pattern, name)?;
        }
        if let Some(method) = method_of(cx, pattern, Key::REPLACE, all)? {
            return cx.call(method, pattern, &[this, by]);
        }
    }
    let text = cx.to_string(this)?;
    let needle = cx.to_string(pattern)?;
    let calls = cx.is_callable(by);
    let by = if calls { by } else { cx.to_string(by)? };
    let Some(first) = find(cx, text, needle, 0)? else { return Ok(text) };
    if calls {
        return replaced_by_calls(cx, text, needle, by, first, all);
    }
    // Once to know the length, and once to write. The error for one that is too long is made after the count: while the
    // store lends the texts nothing may be allocated, so there any halt ends it.
    let mut len = 0;
    let counted = expand(cx, text, needle, by, first, all, |piece| {
        len += piece.len();
        if len > MAX_LENGTH {
            Err(Halt::Interrupted)
        } else {
            Ok(())
        }
    });
    if len > MAX_LENGTH {
        return Err(too_long(cx));
    }
    counted?;
    let wide = lend(cx, text, |t| t.wide()) || lend(cx, by, |t| t.wide());
    fill(cx, len, wide, |out: &mut Filler| {
        expand(cx, text, needle, by, first, all, |piece| {
            out.put(piece);
            Ok(())
        })
    })
}

/// Where to look for the next match after one at `at`. An empty string is found once at each place.
fn after(at: usize, step: usize) -> usize {
    at + step.max(1)
}

/// Gives `out` the pieces of `text` with `by` for `needle`, which is at `first`: there, or everywhere.
fn expand<S: Store>(
    cx: &Scope<'_, S>,
    text: Local,
    needle: Local,
    by: Local,
    first: usize,
    all: bool,
    mut out: impl FnMut(Lent) -> Result<(), Halt>,
) -> Result<(), Halt> {
    lend(cx, text, |t| {
        lend(cx, needle, |n| {
            lend(cx, by, |by| {
                // Past the last `$` there is nothing to look for, however long it is and however many matches there are.
                let special = search::last(cx, by, Lent::One(b"$"), by.len())?.map_or(0, |at| at + 1);
                let (mut from, mut next) = (0, Some(first));
                while let Some(at) = next {
                    cx.charge(1)?;
                    out(t.cut(from, at))?;
                    from = at + n.len();
                    template(cx, by, special, t, at, from, &mut out)?;
                    next = if all { search::first(cx, t, n, after(at, n.len()))? } else { None };
                }
                out(t.cut(from, t.len()))
            })
        })
    })
}

/// The replacement for the match `from..to` of `text`: `$$`, `$&`, `` $` `` and `$'` stand for something. The others
/// need a group that matched, and a string has none (`GetSubstitution`). Every `$` is before `special`.
fn template<S: Store>(
    cx: &Scope<'_, S>,
    by: Lent,
    special: usize,
    text: Lent,
    from: usize,
    to: usize,
    out: &mut impl FnMut(Lent) -> Result<(), Halt>,
) -> Result<(), Halt> {
    let mut written = 0;
    let mut look = 0;
    while let Some(at) = search::first(cx, by.cut(0, special), Lent::One(b"$"), look)? {
        if at + 1 == by.len() {
            break;
        }
        let piece = match u8::try_from(by.at(at + 1)) {
            Ok(b'$') => Lent::One(b"$"),
            Ok(b'&') => text.cut(from, to),
            Ok(b'`') => text.cut(0, from),
            Ok(b'\'') => text.cut(to, text.len()),
            _ => {
                look = at + 1;
                continue;
            }
        };
        out(by.cut(written, at))?;
        out(piece)?;
        written = at + 2;
        look = written;
    }
    out(by.cut(written, by.len()))
}

/// As [`expand`], with what the function `by` gives for each match.
fn replaced_by_calls<'s, S: Store>(cx: &'s Scope<'_, S>, text: Local<'s>, needle: Local, by: Local, first: usize, all: bool) -> Out<'s> {
    let step = length(cx, needle);
    let mut made = Gathered::new(cx)?;
    let mut total_len: usize = 0;
    let (mut from, mut next) = (0, Some(first));
    while let Some(at) = next {
        let each = cx.child();
        each.charge(1)?;
        let given = each.call(by, each.undefined(), &[needle, count(&each, at), text])?;
        let given = each.to_string(given)?;
        let prefix_len = at - from;
        let given_len = length(&each, given);
        match total_len.checked_add(prefix_len).and_then(|n| n.checked_add(given_len)) {
            Some(n) if n <= MAX_LENGTH => total_len = n,
            _ => return Err(too_long(&each)),
        }
        made.push(&each, cut(&each, text, from, at)?)?;
        made.push(&each, given)?;
        from = at + step;
        next = if all { find(&each, text, needle, after(at, step))? } else { None };
    }
    {
        let each = cx.child();
        let text_len = length(&each, text);
        if total_len.checked_add(text_len - from).is_none_or(|n| n > MAX_LENGTH) {
            return Err(too_long(&each));
        }
        made.push(&each, cut(&each, text, from, text_len)?)?;
    }
    made.finish(cx)
}

// ---- case and form ----

fn to_lower_case<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    case::change(cx, this_string(cx, &args, "toLowerCase")?, false)
}

fn to_upper_case<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    case::change(cx, this_string(cx, &args, "toUpperCase")?, true)
}

fn in_locale<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, name: &str, upper: bool, apart: u8) -> Out<'s> {
    let text = this_string(cx, args, name)?;
    let list = crate::intl::canonical_list(cx, args.get(0))?;
    if let Some(tag) = list.first() {
        let lang = tag.split('-').next().unwrap_or("en").to_ascii_lowercase();
        return case::change_locale(cx, text, upper, &lang);
    }
    if let Some(host) = cx.locale() {
        let lang = host.split('-').next().unwrap_or("en").to_ascii_lowercase();
        return case::change_locale(cx, text, upper, &lang);
    }
    if lend(cx, text, |t| t.all(|u| u < 128 && u != u16::from(apart))) {
        return case::change(cx, text, upper);
    }
    Err(Halt::Unsupported("a locale's own rules for case"))
}

fn to_locale_lower_case<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    in_locale(cx, &args, "toLocaleLowerCase", false, b'I')
}

fn to_locale_upper_case<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    in_locale(cx, &args, "toLocaleUpperCase", true, b'i')
}

/// What may be between the digits of two texts, at the same places, for [`digits_in_order`].
const MARKS: &[u8] = b" !\"#%&'()*+,-./:;@TZ[]_";

/// The order of two texts of digits, such as dates of one form: of one length, with the same marks at the same
/// places. The first digit that differs decides in every locale, whatever it makes of the marks.
fn digits_in_order(a: Lent, b: Lent) -> Option<std::cmp::Ordering> {
    let mut order = std::cmp::Ordering::Equal;
    if a.len() != b.len() {
        return None;
    }
    for i in 0..a.len() {
        let (a, b) = (u8::try_from(a.at(i)).ok()?, u8::try_from(b.at(i)).ok()?);
        if a.is_ascii_digit() && b.is_ascii_digit() {
            order = order.then(a.cmp(&b));
        } else if a != b || !MARKS.contains(&a) {
            return None;
        }
    }
    Some(order)
}

/// The ASCII characters that count, in the order of Chrome's English collation. A letter stands for both its cases.
const ENGLISH: &[u8] = b"\t\n\x0B\x0C\r _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$0123456789abcdefghijklmnopqrstuvwxyz";

/// Each ASCII character's place in [`ENGLISH`], from 1. The other control characters count for nothing and have none.
const PLACES: [u8; 128] = {
    let mut places = [0; 128];
    let mut i = 0;
    while i < ENGLISH.len() {
        places[ENGLISH[i] as usize] = i as u8 + 1;
        places[ENGLISH[i].to_ascii_uppercase() as usize] = i as u8 + 1;
        i += 1;
    }
    places
};

/// The order of two texts in English when both are made of [`ENGLISH`]: the first place that differs decides, then the
/// length, then the first letter that differs in its case, where the small one comes first.
fn english_order(a: Lent, b: Lent) -> Option<std::cmp::Ordering> {
    let place = |unit: u16| PLACES.get(usize::from(unit)).copied().unwrap_or(0);
    if !a.all(|unit| place(unit) != 0) || !b.all(|unit| place(unit) != 0) {
        return None;
    }
    let mut case = std::cmp::Ordering::Equal;
    for i in 0..a.len().min(b.len()) {
        let (a, b) = (a.at(i), b.at(i));
        if a != b {
            let order = place(a).cmp(&place(b));
            if order.is_ne() {
                return Some(order);
            }
            case = case.then(b.cmp(&a));
        }
    }
    Some(a.len().cmp(&b.len()).then(case))
}

/// The locales whose order was compared with Chrome's.
const ENGLISH_LOCALES: [&str; 2] = ["en", "en-US"];

/// The longest text the order of a whole language is asked for: nothing can interrupt that.
pub(crate) const LONGEST: usize = 1 << 20;

/// The order of two texts in English where [`english_order`] has none, if the realm was given one that knows it.
fn in_full<S: Store>(cx: &Scope<'_, S>, a: Lent, b: Lent) -> Option<std::cmp::Ordering> {
    let units = |text: Lent| each!(text, units => units.iter().map(|u| u.unit()).collect::<Vec<u16>>());
    if a.len().max(b.len()) > LONGEST {
        return None;
    }
    cx.collate(ENGLISH_LOCALES[0], &units(a), &units(b))
}

fn locale_compare<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let text = this_string(cx, &args, "localeCompare")?;
    let other = cx.to_string(args.get(0))?;
    let named = args.get(1);
    let english = if cx.is_undefined(named) {
        cx.locale().is_some_and(|locale| ENGLISH_LOCALES.contains(&locale))
    } else {
        cx.kind(named) == Kind::String && lend(cx, named, |l| ENGLISH_LOCALES.iter().any(|name| l.same(Lent::One(name.as_bytes()))))
    };
    if !cx.is_undefined(args.get(2)) || !(english || cx.is_undefined(named)) {
        return crate::intl::collator::compare_with(cx, text, other, named, args.get(2));
    }
    cx.charge(work(length(cx, text)).saturating_add(work(length(cx, other))))?;
    let order = lend(cx, text, |a| {
        lend(cx, other, |b| {
            if a.same(b) {
                Some(std::cmp::Ordering::Equal)
            } else if english {
                english_order(a, b).or_else(|| in_full(cx, a, b))
            } else {
                digits_in_order(a, b)
            }
        })
    });
    order.map(|order| cx.int(order as i32)).ok_or(Halt::Unsupported("the order of two texts in a locale"))
}

/// Unicode normalization (`NFC`, `NFD`, `NFKC`, `NFKD`) with ASCII/Latin-1 fast path and ICU4X fallback.
fn normalize<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let text = this_string(cx, &args, "normalize")?;
    let form = if cx.is_undefined(args.get(0)) { cx.string("NFC")? } else { cx.to_string(args.get(0))? };
    let forms: [(&'static str, u16); 4] = [("NFC", 0x100), ("NFD", 0xC0), ("NFKC", 0xA0), ("NFKD", 0xA0)];
    let Some((name, end)) = lend(cx, form, |f| forms.into_iter().find(|(n, _)| f.same(Lent::One(n.as_bytes())))) else {
        return Err(cx.range_error("The normalization form should be one of NFC, NFD, NFKC, NFKD."));
    };
    cx.charge(work(length(cx, text)))?;
    if lend(cx, text, |t| t.all(|u| u < end)) {
        return Ok(text);
    }
    let units = cx.units(text);
    let out = cx.normalize(name, &units).ok_or(Halt::Unsupported("String.prototype.normalize where something may change"))?;
    cx.string_units(&out)
}

fn is_well_formed<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let text = this_string(cx, &args, "isWellFormed")?;
    cx.charge(work(length(cx, text)))?;
    Ok(cx.boolean(lend(cx, text, |t| t.lone(0)).is_none()))
}

fn to_well_formed<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let text = this_string(cx, &args, "toWellFormed")?;
    cx.charge(work(length(cx, text)))?;
    if lend(cx, text, |t| t.lone(0)).is_none() {
        return Ok(text);
    }
    fill(cx, length(cx, text), true, |out| {
        lend(cx, text, |t| {
            let mut from = 0;
            while let Some(at) = t.lone(from) {
                out.put(t.cut(from, at));
                out.push(0xFFFD);
                from = at + 1;
            }
            out.put(t.cut(from, t.len()));
        });
        Ok(())
    })
}

// ---- the functions that put a string in a tag ----

/// `open`, `this`, `close`. Where `open` ends in a quote the argument comes after it, as the attribute's value.
fn tagged<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, name: &str, open: &'static [u8], close: &'static [u8]) -> Out<'s> {
    let text = Piece::Of(this_string(cx, args, name)?);
    if !open.ends_with(b"\"") {
        return join(cx, &[Piece::Ascii(open), text, Piece::Ascii(close)]);
    }
    let value = Piece::Quoted(cx.to_string(args.get(0))?);
    join(cx, &[Piece::Ascii(open), value, Piece::Ascii(b"\">"), text, Piece::Ascii(close)])
}

macro_rules! tags {
    ($($function:ident $name:literal $open:literal $close:literal,)*) => {$(
        fn $function<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
            tagged(cx, &args, $name, $open, $close)
        }
    )*};
}

tags! {
    anchor "anchor" b"<a name=\"" b"</a>",
    big "big" b"<big>" b"</big>",
    blink "blink" b"<blink>" b"</blink>",
    bold "bold" b"<b>" b"</b>",
    fixed "fixed" b"<tt>" b"</tt>",
    fontcolor "fontcolor" b"<font color=\"" b"</font>",
    fontsize "fontsize" b"<font size=\"" b"</font>",
    italics "italics" b"<i>" b"</i>",
    link_to "link" b"<a href=\"" b"</a>",
    small "small" b"<small>" b"</small>",
    strike "strike" b"<strike>" b"</strike>",
    sub "sub" b"<sub>" b"</sub>",
    sup "sup" b"<sup>" b"</sup>",
}
