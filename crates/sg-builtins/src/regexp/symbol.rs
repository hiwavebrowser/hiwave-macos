//! `RegExp.prototype` symbol methods (`[Symbol.match]`, `[Symbol.matchAll]`, `[Symbol.replace]`,
//! `[Symbol.search]`, `[Symbol.split]`), `%RegExpStringIteratorPrototype%`, and the `RegExpCreate`
//! fallback used by `String.prototype.{match, matchAll, search}`.
use super::run::{executed, program, regexp_exec, Executed};
use super::{checked, plain, set_last, set_last_value};
use crate::buffer::species_constructor;
use crate::iterator::{result as iter_result, wrong_receiver};
use crate::message::wrong_value;
use crate::string::text::{lend, length, unit, work, MAX_LENGTH};
use crate::string::{cut, Gathered};
use crate::{element, kept, length_of, Out};
use sg_vm::{names, Args, Attrs, Class, Halt, Key, Local, NativeFn, Scope, Store};

/// Internal slots of a `RegExpStringIterator`.
const ITER_REGEXP: u8 = 0;
const ITER_STRING: u8 = 1;
const ITER_FLAGS: u8 = 2;

const FLAG_GLOBAL: i32 = 1;
const FLAG_UNICODE: i32 = 2;

pub(super) fn install<S: Store>(cx: &Scope<'_, S>, proto: Local) -> Result<(), Halt> {
    let iter_proto = cx.object_with(cx.at(kept::ITERATOR_PROTO), Class::Ordinary, 0)?;
    cx.keep(kept::REGEXP_ITERATOR_PROTO, iter_proto);
    cx.method(iter_proto, "next", 0, match_all_next::<S>)?;
    cx.define(iter_proto, Key::TO_STRING_TAG, cx.string("RegExp String Iterator")?, Attrs::CONFIGURABLE)?;

    let methods: [(Key, &str, u32, NativeFn<S>); 5] = [
        (Key::MATCH, "[Symbol.match]", 1, match_::<S>),
        (Key::MATCH_ALL, "[Symbol.matchAll]", 1, match_all::<S>),
        (Key::REPLACE, "[Symbol.replace]", 2, replace::<S>),
        (Key::SEARCH, "[Symbol.search]", 1, search::<S>),
        (Key::SPLIT, "[Symbol.split]", 2, split::<S>),
    ];
    for (key, name, arity, f) in methods {
        let each = cx.child();
        let func = each.function(name, arity, f)?;
        each.define(proto, key, func, Attrs::HIDDEN)?;
    }
    Ok(())
}

/// `RegExpCreate(pattern, flags)` followed by `Invoke(rx, key, [text])` for `String.prototype.{match, matchAll, search}`.
pub(crate) fn by_pattern<'s, S: Store>(cx: &'s Scope<'_, S>, text: Local<'s>, pattern: Local<'s>, key: Key, global: bool) -> Out<'s> {
    let flags = if global { cx.string("g")? } else { cx.undefined() };
    let (source, flags) = checked(cx, pattern, flags)?;
    let rx = cx.regexp(cx.at(kept::REGEXP), source, flags.bits())?;
    let method = cx.get(rx, key)?;
    if !cx.is_callable(method) {
        return Err(wrong_value(cx, method, " is not a function"));
    }
    cx.call(method, rx, &[text])
}

fn require_object<S: Store>(cx: &Scope<'_, S>, value: Local, method: &str) -> Result<(), Halt> {
    if cx.is_object(value) {
        Ok(())
    } else {
        Err(wrong_receiver(cx, value, method))
    }
}

fn has_flag<S: Store>(cx: &Scope<'_, S>, flags: Local, letter: u8) -> bool {
    lend(cx, flags, |t| !t.all(|u| u != u16::from(letter)))
}

/// `AdvanceStringIndex(S, index, unicode)`.
pub(super) fn advance_string_index<S: Store>(cx: &Scope<'_, S>, text: Local, index: u64, unicode: bool) -> u64 {
    if !unicode {
        return index + 1;
    }
    let len = length(cx, text) as u64;
    if index + 1 >= len {
        return index + 1;
    }
    let at = index as usize;
    let first = unit(cx, text, at);
    if (0xD800..=0xDBFF).contains(&first) {
        let second = unit(cx, text, at + 1);
        if (0xDC00..=0xDFFF).contains(&second) {
            return index + 2;
        }
    }
    index + 1
}

// ---- [Symbol.match] ----

fn match_<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let rx = args.this();
    require_object(cx, rx, "RegExp.prototype.@@match")?;
    let s = cx.to_string(args.get(0))?;
    if plain::is_plain(cx, rx, false) {
        let program = program(cx, rx)?;
        if program.flags.global() {
            return plain::match_global(cx, rx, s, program);
        }
        return Ok(regexp_exec(cx, rx, s)?.unwrap_or_else(|| cx.null()));
    }
    let flags = cx.to_string(cx.get(rx, names::FLAGS)?)?;
    if !has_flag(cx, flags, b'g') {
        return Ok(regexp_exec(cx, rx, s)?.unwrap_or_else(|| cx.null()));
    }
    let full_unicode = has_flag(cx, flags, b'u') || has_flag(cx, flags, b'v');
    set_last(cx, rx, 0)?;
    let array = cx.array()?;
    let mut n: u32 = 0;
    loop {
        let each = cx.child();
        each.charge(1)?;
        let Some(matched) = regexp_exec(&each, rx, s)? else {
            return Ok(if n == 0 { cx.null() } else { array });
        };
        let match_str = each.to_string(each.get(matched, Key::Index(0))?)?;
        each.define(array, Key::Index(n), match_str, Attrs::DATA)?;
        if length(&each, match_str) == 0 {
            let this_index = each.to_length(each.get(rx, names::LAST_INDEX)?)?;
            let next_index = advance_string_index(&each, s, this_index, full_unicode);
            set_last(&each, rx, next_index)?;
        }
        n = n.checked_add(1).ok_or(Halt::Unsupported("too many RegExp matches"))?;
    }
}

// ---- [Symbol.matchAll] and %RegExpStringIteratorPrototype% ----

fn match_all<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let r = args.this();
    require_object(cx, r, "RegExp.prototype.@@matchAll")?;
    let s = cx.to_string(args.get(0))?;
    let ctor = species_constructor(cx, r)?.unwrap_or_else(|| cx.at(kept::REGEXP_CONSTRUCTOR));
    let flags = cx.to_string(cx.get(r, names::FLAGS)?)?;
    let matcher = cx.construct(ctor, &[r, flags])?;
    let last_index = cx.to_length(cx.get(r, names::LAST_INDEX)?)?;
    set_last(cx, matcher, last_index)?;
    let global = has_flag(cx, flags, b'g');
    let full_unicode = has_flag(cx, flags, b'u') || has_flag(cx, flags, b'v');
    let bits = if global { FLAG_GLOBAL } else { 0 } | if full_unicode { FLAG_UNICODE } else { 0 };
    let iter = cx.object_with(cx.at(kept::REGEXP_ITERATOR_PROTO), Class::RegExpStringIterator, 3)?;
    cx.set_slot(iter, ITER_REGEXP, matcher);
    cx.set_slot(iter, ITER_STRING, s);
    cx.set_slot(iter, ITER_FLAGS, cx.int(bits));
    Ok(iter)
}

fn match_all_next<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = args.this();
    if !cx.is_object(this) || cx.class(this) != Class::RegExpStringIterator {
        return Err(wrong_receiver(cx, this, "%RegExpStringIterator%.prototype.next"));
    }
    let rx = cx.slot(this, ITER_REGEXP)?;
    if cx.is_undefined(rx) {
        return iter_result(cx, cx.undefined(), true);
    }
    let s = cx.slot(this, ITER_STRING)?;
    let bits = cx.to_int32(cx.slot(this, ITER_FLAGS)?)?;
    let Some(matched) = regexp_exec(cx, rx, s)? else {
        cx.set_slot(this, ITER_REGEXP, cx.undefined());
        cx.set_slot(this, ITER_STRING, cx.undefined());
        return iter_result(cx, cx.undefined(), true);
    };
    if (bits & FLAG_GLOBAL) == 0 {
        cx.set_slot(this, ITER_REGEXP, cx.undefined());
        cx.set_slot(this, ITER_STRING, cx.undefined());
        return iter_result(cx, matched, false);
    }
    let match_str = cx.to_string(cx.get(matched, Key::Index(0))?)?;
    if length(cx, match_str) == 0 {
        let this_index = cx.to_length(cx.get(rx, names::LAST_INDEX)?)?;
        let next_index = advance_string_index(cx, s, this_index, (bits & FLAG_UNICODE) != 0);
        set_last(cx, rx, next_index)?;
    }
    iter_result(cx, matched, false)
}

// ---- [Symbol.replace] ----

fn replace<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let rx = args.this();
    require_object(cx, rx, "RegExp.prototype.@@replace")?;
    let s = cx.to_string(args.get(0))?;
    let len_s = length(cx, s);
    let replace_value = args.get(1);
    let functional = cx.is_callable(replace_value);
    let replace_str = if functional { replace_value } else { cx.to_string(replace_value)? };
    if plain::is_plain(cx, rx, false) {
        return plain::replace(cx, rx, s, replace_str, program(cx, rx)?);
    }
    let flags = cx.to_string(cx.get(rx, names::FLAGS)?)?;
    let global = has_flag(cx, flags, b'g');
    let full_unicode = global && (has_flag(cx, flags, b'u') || has_flag(cx, flags, b'v'));
    if global {
        set_last(cx, rx, 0)?;
    }

    let results = cx.array()?;
    let mut results_len: u32 = 0;
    loop {
        let each = cx.child();
        each.charge(1)?;
        let Some(matched) = regexp_exec(&each, rx, s)? else {
            break;
        };
        each.define(results, Key::Index(results_len), matched, Attrs::DATA)?;
        results_len = results_len.checked_add(1).ok_or(Halt::Unsupported("too many RegExp matches"))?;
        if !global {
            break;
        }
        let match_str = each.to_string(each.get(matched, Key::Index(0))?)?;
        if length(&each, match_str) == 0 {
            let this_index = each.to_length(each.get(rx, names::LAST_INDEX)?)?;
            let next_index = advance_string_index(&each, s, this_index, full_unicode);
            set_last(&each, rx, next_index)?;
        }
    }

    let mut accumulated = Some(Gathered::new(cx)?);
    let mut total_len: usize = 0;
    let mut overflow = false;
    let mut next_source_pos: usize = 0;
    for i in 0..results_len {
        let each = cx.child();
        each.charge(1)?;
        let result = each.get(results, Key::Index(i))?;
        let n_captures = length_of(&each, result)?.saturating_sub(1);
        let matched = each.to_string(each.get(result, Key::Index(0))?)?;
        let match_len = length(&each, matched);
        let position = each.to_integer(each.get(result, names::INDEX)?)?.clamp(0.0, len_s as f64) as usize;

        if functional && n_captures > 65_530 {
            return Err(Halt::Unsupported("more arguments than a call can take"));
        }
        let captures = each.array()?;
        let mut cap_count: u32 = 0;
        for n in 1..=n_captures {
            let sub = each.child();
            sub.charge(1)?;
            let mut cap = sub.get(result, element(&sub, n)?)?;
            if !sub.is_undefined(cap) {
                cap = sub.to_string(cap)?;
            }
            sub.define(captures, Key::Index(cap_count), cap, Attrs::DATA)?;
            cap_count = cap_count.checked_add(1).ok_or(Halt::Unsupported("too many RegExp captures"))?;
        }

        let mut named_captures = each.get(result, names::GROUPS)?;
        let keep = position >= next_source_pos;
        if functional {
            let mut call_args = Vec::with_capacity(cap_count as usize + 4);
            call_args.push(matched);
            for c in 0..cap_count {
                call_args.push(each.get(captures, Key::Index(c))?);
            }
            call_args.push(each.number(position as f64));
            call_args.push(s);
            if !each.is_undefined(named_captures) {
                call_args.push(named_captures);
            }
            let replacement = each.to_string(each.call(replace_value, each.undefined(), &call_args)?)?;
            if keep {
                if !overflow {
                    let prefix_len = position - next_source_pos;
                    let rep_len = length(&each, replacement);
                    match total_len.checked_add(prefix_len).and_then(|n| n.checked_add(rep_len)) {
                        Some(n) if n <= MAX_LENGTH => {
                            total_len = n;
                            if let Some(acc) = accumulated.as_mut() {
                                acc.push(&each, cut(&each, s, next_source_pos, position)?)?;
                                acc.push(&each, replacement)?;
                            }
                        }
                        _ => {
                            overflow = true;
                            accumulated = None;
                        }
                    }
                }
                next_source_pos = position.saturating_add(match_len);
            }
        } else {
            if !each.is_undefined(named_captures) {
                named_captures = each.to_object(named_captures)?;
            }
            if keep && !overflow {
                let prefix_len = position - next_source_pos;
                match total_len.checked_add(prefix_len) {
                    Some(n) if n <= MAX_LENGTH => {
                        total_len = n;
                        if let Some(acc) = accumulated.as_mut() {
                            acc.push(&each, cut(&each, s, next_source_pos, position)?)?;
                        }
                    }
                    _ => {
                        overflow = true;
                        accumulated = None;
                    }
                }
            }
            push_substitution(
                &each,
                matched,
                s,
                position,
                captures,
                cap_count,
                named_captures,
                replace_str,
                keep,
                &mut accumulated,
                &mut total_len,
                &mut overflow,
            )?;
            if keep {
                next_source_pos = position.saturating_add(match_len);
            }
        }
    }
    if overflow {
        return Err(cx.range_error("Invalid string length"));
    }
    let mut accumulated = accumulated.expect("accumulated present when not overflowed");
    if next_source_pos < len_s {
        let tail_len = len_s - next_source_pos;
        if total_len.checked_add(tail_len).is_none_or(|n| n > MAX_LENGTH) {
            return Err(cx.range_error("Invalid string length"));
        }
        let tail = cx.child();
        accumulated.push(&tail, cut(&tail, s, next_source_pos, len_s)?)?;
    }
    accumulated.finish(cx)
}

fn push_piece<S: Store>(
    scope: &Scope<'_, S>,
    piece: Local,
    keep: bool,
    accumulated: &mut Option<Gathered>,
    total_len: &mut usize,
    overflow: &mut bool,
) -> Result<(), Halt> {
    if !keep || *overflow {
        return Ok(());
    }
    let piece_len = length(scope, piece);
    match total_len.checked_add(piece_len) {
        Some(n) if n <= MAX_LENGTH => {
            *total_len = n;
            if let Some(acc) = accumulated.as_mut() {
                acc.push(scope, piece)?;
            }
        }
        _ => {
            *overflow = true;
            *accumulated = None;
        }
    }
    Ok(())
}

/// Streams `GetSubstitution` pieces directly into `accumulated` without building intermediate copies.
/// When `keep` is false or `overflow` becomes true, side effects (named-capture getters and `ToString`)
/// still run while output pieces are discarded.
#[allow(clippy::too_many_arguments)]
fn push_substitution<S: Store>(
    cx: &Scope<'_, S>,
    matched: Local,
    text: Local,
    position: usize,
    captures: Local,
    cap_count: u32,
    named_captures: Local,
    template: Local,
    keep: bool,
    accumulated: &mut Option<Gathered>,
    total_len: &mut usize,
    overflow: &mut bool,
) -> Result<(), Halt> {
    let units = cx.units(template);
    cx.charge(work(units.len()))?;
    if !units.contains(&u16::from(b'$')) {
        return push_piece(cx, template, keep, accumulated, total_len, overflow);
    }
    let len = units.len();
    let text_len = length(cx, text);
    let tail_pos = position.saturating_add(length(cx, matched));
    let mut written = 0;
    let mut i = 0;

    while i < len {
        let Some(rel) = units[i..].iter().position(|&u| u == u16::from(b'$')) else {
            break;
        };
        let at = i + rel;
        if at + 1 >= len {
            break;
        }
        let each = cx.child();
        each.charge(1)?;
        let next = units[at + 1];
        match u8::try_from(next) {
            Ok(b'$') => {
                if keep && !*overflow {
                    push_piece(&each, cut(&each, template, written, at)?, keep, accumulated, total_len, overflow)?;
                    push_piece(&each, each.string("$")?, keep, accumulated, total_len, overflow)?;
                }
                written = at + 2;
                i = written;
            }
            Ok(b'&') => {
                if keep && !*overflow {
                    push_piece(&each, cut(&each, template, written, at)?, keep, accumulated, total_len, overflow)?;
                    push_piece(&each, matched, keep, accumulated, total_len, overflow)?;
                }
                written = at + 2;
                i = written;
            }
            Ok(b'`') => {
                if keep && !*overflow {
                    push_piece(&each, cut(&each, template, written, at)?, keep, accumulated, total_len, overflow)?;
                    push_piece(&each, cut(&each, text, 0, position)?, keep, accumulated, total_len, overflow)?;
                }
                written = at + 2;
                i = written;
            }
            Ok(b'\'') => {
                if keep && !*overflow {
                    push_piece(&each, cut(&each, template, written, at)?, keep, accumulated, total_len, overflow)?;
                    if tail_pos < text_len {
                        push_piece(&each, cut(&each, text, tail_pos, text_len)?, keep, accumulated, total_len, overflow)?;
                    }
                }
                written = at + 2;
                i = written;
            }
            Ok(d @ b'0'..=b'9') => {
                let d1 = u32::from(d - b'0');
                let second = units.get(at + 2).copied().and_then(|u| u8::try_from(u).ok()).filter(u8::is_ascii_digit);
                let chosen = match second {
                    Some(d2) if (1..=cap_count).contains(&(d1 * 10 + u32::from(d2 - b'0'))) => Some((d1 * 10 + u32::from(d2 - b'0'), 3)),
                    _ if (1..=cap_count).contains(&d1) => Some((d1, 2)),
                    _ => None,
                };
                if let Some((index, advance)) = chosen {
                    let cap = each.get(captures, Key::Index(index - 1))?;
                    if keep && !*overflow {
                        push_piece(&each, cut(&each, template, written, at)?, keep, accumulated, total_len, overflow)?;
                        if !each.is_undefined(cap) {
                            push_piece(&each, cap, keep, accumulated, total_len, overflow)?;
                        }
                    }
                    written = at + advance;
                    i = written;
                } else {
                    i = at + 1;
                }
            }
            Ok(b'<') if !each.is_undefined(named_captures) => {
                if let Some(rel_gt) = units[at + 2..].iter().position(|&u| u == u16::from(b'>')) {
                    let gt = at + 2 + rel_gt;
                    let name = each.string_units(&units[at + 2..gt])?;
                    let key = each.to_key(name)?;
                    let capture = each.get(named_captures, key)?;
                    let capture_str = if each.is_undefined(capture) { None } else { Some(each.to_string(capture)?) };
                    if keep && !*overflow {
                        push_piece(&each, cut(&each, template, written, at)?, keep, accumulated, total_len, overflow)?;
                        if let Some(s) = capture_str {
                            push_piece(&each, s, keep, accumulated, total_len, overflow)?;
                        }
                    }
                    written = gt + 1;
                    i = written;
                } else {
                    i = at + 2;
                }
            }
            _ => i = at + 1,
        }
    }
    if written < len && keep && !*overflow {
        let tail = cx.child();
        push_piece(&tail, cut(&tail, template, written, len)?, keep, accumulated, total_len, overflow)?;
    }
    Ok(())
}

// ---- [Symbol.search] ----

fn search<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let rx = args.this();
    require_object(cx, rx, "RegExp.prototype.@@search")?;
    let s = cx.to_string(args.get(0))?;
    let prev_last = cx.get(rx, names::LAST_INDEX)?;
    if !cx.same_value(prev_last, cx.int(0))? {
        set_last_value(cx, rx, cx.int(0))?;
    }
    let result = executed(cx, rx, s)?;
    let curr_last = cx.get(rx, names::LAST_INDEX)?;
    if !cx.same_value(curr_last, prev_last)? {
        set_last_value(cx, rx, prev_last)?;
    }
    match result {
        Some(Executed::Object(result)) => cx.get(result, names::INDEX),
        Some(Executed::Match(range, _)) => Ok(cx.number(range.start as f64)),
        None => Ok(cx.int(-1)),
    }
}

// ---- [Symbol.split] ----

fn split<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let rx = args.this();
    require_object(cx, rx, "RegExp.prototype.@@split")?;
    let s = cx.to_string(args.get(0))?;
    // A limit that is an object runs code after the splitter was made, and before the splitter's `exec` is read.
    if !cx.is_object(args.get(1)) && plain::is_plain(cx, rx, true) {
        let program = program(cx, rx)?;
        let limit = if cx.is_undefined(args.get(1)) { u32::MAX } else { cx.to_uint32(args.get(1))? };
        return plain::split(cx, s, program, limit);
    }
    let ctor = species_constructor(cx, rx)?.unwrap_or_else(|| cx.at(kept::REGEXP_CONSTRUCTOR));
    let flags = cx.to_string(cx.get(rx, names::FLAGS)?)?;
    let unicode_matching = has_flag(cx, flags, b'u') || has_flag(cx, flags, b'v');
    let new_flags = if has_flag(cx, flags, b'y') {
        flags
    } else {
        let mut units = cx.units(flags);
        cx.charge(work(units.len()))?;
        if units.len() >= MAX_LENGTH {
            return Err(cx.range_error("Invalid string length"));
        }
        units.push(u16::from(b'y'));
        cx.string_units(&units)?
    };
    let splitter = cx.construct(ctor, &[rx, new_flags])?;
    let array = cx.array()?;
    let mut length_a: u32 = 0;
    let lim = if cx.is_undefined(args.get(1)) { u32::MAX } else { cx.to_uint32(args.get(1))? };
    if lim == 0 {
        return Ok(array);
    }
    let size = length(cx, s);
    if size == 0 {
        if regexp_exec(cx, splitter, s)?.is_some() {
            return Ok(array);
        }
        cx.define(array, Key::Index(0), s, Attrs::DATA)?;
        return Ok(array);
    }
    let mut p: usize = 0;
    let mut q: usize = 0;
    while q < size {
        let each = cx.child();
        each.charge(1)?;
        set_last(&each, splitter, q as u64)?;
        let Some(z) = regexp_exec(&each, splitter, s)? else {
            q = advance_string_index(&each, s, q as u64, unicode_matching) as usize;
            continue;
        };
        let e = each.to_length(each.get(splitter, names::LAST_INDEX)?)?.min(size as u64) as usize;
        if e == p {
            q = advance_string_index(&each, s, q as u64, unicode_matching) as usize;
            continue;
        }
        each.define(array, Key::Index(length_a), cut(&each, s, p, q)?, Attrs::DATA)?;
        length_a += 1;
        if length_a == lim {
            return Ok(array);
        }
        p = e;
        let num_caps = length_of(&each, z)?.saturating_sub(1);
        for i in 1..=num_caps {
            let sub = each.child();
            sub.charge(1)?;
            let next_capture = sub.get(z, element(&sub, i)?)?;
            sub.define(array, Key::Index(length_a), next_capture, Attrs::DATA)?;
            length_a += 1;
            if length_a == lim {
                return Ok(array);
            }
        }
        q = p;
    }
    cx.define(array, Key::Index(length_a), cut(cx, s, p, size)?, Attrs::DATA)?;
    Ok(array)
}
