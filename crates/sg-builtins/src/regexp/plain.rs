//! `split`, `match` and `replace` for a regular expression that nothing was changed about: neither the object, nor
//! `RegExp.prototype`, nor for `split` the constructor's species. What the specification reads and calls is then known,
//! and none of it runs code of the program, so the matches are taken from the matcher one after the other. Everything
//! else goes the specification's way, in [`super::symbol`].
use super::last::Last;
use super::run::{captures, find, matched, program, record, Program};
use super::set_last;
use super::symbol::advance_string_index;
use crate::string::cut;
use crate::string::text::{fill, lend, length, too_long, work, Lent, MAX_LENGTH};
use crate::{kept, Out};
use sg_vm::{names, Attrs, Class, Halt, Key, Local, Scope, Store, Word};
use std::ops::Range;
use std::rc::Rc;

/// What `RegExp.prototype` has as the realm made it, each in the slot of its place here: the getters that `flags` asks,
/// `flags`, `exec`, and what `split` reads besides.
const PROTOTYPE: [Key; 12] = [
    names::HAS_INDICES,
    names::GLOBAL,
    names::IGNORE_CASE,
    names::MULTILINE,
    names::DOT_ALL,
    names::UNICODE,
    names::STICKY,
    names::UNICODE_SETS,
    names::FLAGS,
    names::EXEC,
    names::CONSTRUCTOR,
    Key::MATCH,
];
/// The first so many of them are getters, as is the species.
const GETTERS: u8 = 9;
/// How many of them `match` and `replace` read.
const WITHOUT_SPLIT: usize = 10;
/// The slot of `RegExp[Symbol.species]`'s getter.
const SPECIES: u8 = PROTOTYPE.len() as u8;

/// Remembers the realm's own, before the program can change them.
pub(super) fn install<S: Store>(outer: &Scope<'_, S>, proto: Local, regexp: Local) -> Result<(), Halt> {
    let cx = outer.child();
    let made = cx.object_with(cx.null(), Class::Ordinary, SPECIES + 1)?;
    for (slot, (object, key)) in (0..).zip(PROTOTYPE.map(|key| (proto, key)).into_iter().chain([(regexp, Key::SPECIES)])) {
        let each = cx.child();
        let (_, value, _) = each.own(object, key)?.ok_or(Halt::Unsupported("a regular expression without the library"))?;
        each.set_slot(made, slot, value);
    }
    cx.keep(kept::REGEXP_MADE, made);
    Ok(())
}

/// Whether everything that `match` and `replace` (and `split`) read of `regexp` is as the realm made it.
pub(super) fn is_plain<S: Store>(cx: &Scope<'_, S>, regexp: Local, split: bool) -> bool {
    let store = cx.store();
    let (object, proto, made) = (cx.peek(regexp), cx.peek(cx.at(kept::REGEXP)), cx.peek(cx.at(kept::REGEXP_MADE)));
    if store.class(object) != Class::RegExp || store.proto(object).bits() != proto.bits() {
        return false;
    }
    let same = |holder, key, slot| {
        let getter = slot < GETTERS || slot == SPECIES;
        store.own(holder, key).is_some_and(|own| own.attrs.accessor() == getter && own.value.bits() == store.slot(made, slot).bits())
    };
    let read = if split { &PROTOTYPE[..] } else { &PROTOTYPE[..WITHOUT_SPLIT] };
    (0..).zip(read).all(|(slot, &key)| store.own(object, key).is_none() && same(proto, key, slot))
        && (!split || same(cx.peek(cx.at(kept::REGEXP_CONSTRUCTOR)), Key::SPECIES, SPECIES))
}

/// The matches in `text` as repeated `exec` finds them.
struct Matches {
    program: Rc<Program>,
    text_len: usize,
    from: usize,
    /// Where the last match that counts can start.
    last_start: usize,
    /// The groups of the match given last.
    groups: Vec<Option<Range<usize>>>,
    last: Option<Last>,
}

impl Matches {
    fn new(program: Rc<Program>, text_len: usize) -> Self {
        Matches { program, text_len, from: 0, last_start: text_len, groups: Vec::new(), last: None }
    }

    /// The first match from `from` on. The caller moves `from`.
    fn next<S: Store>(&mut self, cx: &Scope<'_, S>, text: Local, sticky: bool) -> Result<Option<Range<usize>>, Halt> {
        if self.from > self.text_len {
            return Ok(None);
        }
        let found = match find(cx, &self.program, text, self.from, sticky) {
            Ok(found) => found.filter(|range| range.start <= self.last_start),
            Err(halt) => {
                self.remember(cx, text)?;
                return Err(halt);
            }
        };
        let end = found.as_ref().map_or(self.text_len, |range| range.end);
        cx.charge(work(end.saturating_sub(self.from)))?;
        if let Some(range) = &found {
            captures(cx, &mut self.groups)?;
            self.last = Some(Last::new(range.clone(), self.groups.iter().cloned()));
        }
        Ok(found)
    }

    /// [`Matches::next`] for `match` and `replace` with `g`: goes on behind the match, by a character if it is empty.
    fn next_global<S: Store>(&mut self, cx: &Scope<'_, S>, text: Local) -> Result<Option<Range<usize>>, Halt> {
        let found = self.next(cx, text, self.program.flags.sticky())?;
        if let Some(range) = &found {
            self.from = if range.is_empty() { self.after(cx, text, range.end) } else { range.end };
        }
        Ok(found)
    }

    fn after<S: Store>(&self, cx: &Scope<'_, S>, text: Local, at: usize) -> usize {
        advance_string_index(cx, text, at as u64, self.program.flags.reads_code_points()) as usize
    }

    /// Leaves the last match to `RegExp.$1` and its like.
    fn remember<S: Store>(&mut self, cx: &Scope<'_, S>, text: Local) -> Result<(), Halt> {
        self.last.take().map_or(Ok(()), |last| record(cx, text, last))
    }
}

// ---- match ----

/// `match` with `g`.
pub(super) fn match_global<'s, S: Store>(cx: &'s Scope<'_, S>, regexp: Local, text: Local, program: Rc<Program>) -> Out<'s> {
    set_last(cx, regexp, 0)?;
    let mut matches = Matches::new(program, length(cx, text));
    let array = cx.array()?;
    let mut count = 0;
    while let Some(range) = matches.next_global(cx, text)? {
        let each = cx.child();
        each.define(array, Key::Index(count), cut(&each, text, range.start, range.end)?, Attrs::DATA)?;
        count += 1;
    }
    matches.remember(cx, text)?;
    Ok(if count == 0 { cx.null() } else { array })
}

// ---- split ----

/// `split`: the specification tries a sticky copy at every place, and what it finds first is the first match from there.
pub(super) fn split<'s, S: Store>(cx: &'s Scope<'_, S>, text: Local<'s>, program: Rc<Program>, limit: u32) -> Out<'s> {
    let array = cx.array()?;
    if limit == 0 {
        return Ok(array);
    }
    let size = length(cx, text);
    let mut matches = Matches::new(program, size);
    // The end of a text is no place to split at, and is not tried.
    matches.last_start = size.saturating_sub(1);
    let mut count = 0;
    let mut add = |scope: &Scope<'_, S>, part: Local| -> Result<bool, Halt> {
        scope.define(array, Key::Index(count), part, Attrs::DATA)?;
        count += 1;
        Ok(count == limit)
    };
    if size == 0 {
        if matches.next(cx, text, false)?.is_none() {
            add(cx, text)?;
        }
        matches.remember(cx, text)?;
        return Ok(array);
    }
    let mut done = 0;
    while matches.from < size {
        let Some(range) = matches.next(cx, text, false)? else { break };
        if range.end == done {
            matches.from = matches.after(cx, text, range.start);
            continue;
        }
        let each = cx.child();
        let mut full = add(&each, cut(&each, text, done, range.start)?)?;
        for group in &matches.groups {
            if full {
                break;
            }
            let sub = each.child();
            sub.charge(1)?;
            full = add(&sub, part(&sub, text, group.as_ref())?)?;
        }
        if full {
            matches.remember(cx, text)?;
            return Ok(array);
        }
        done = range.end;
        matches.from = done;
    }
    add(cx, cut(cx, text, done, size)?)?;
    matches.remember(cx, text)?;
    Ok(array)
}

/// What a group matched, or `undefined`.
fn part<'s, S: Store>(cx: &'s Scope<'_, S>, text: Local<'s>, group: Option<&Range<usize>>) -> Out<'s> {
    group.map_or_else(|| Ok(cx.undefined()), |range| cut(cx, text, range.start, range.end))
}

// ---- replace ----

/// `replace`, where `by` is a function or a string already.
pub(super) fn replace<'s, S: Store>(cx: &'s Scope<'_, S>, regexp: Local, text: Local<'s>, by: Local<'s>, program: Rc<Program>) -> Out<'s> {
    let mut matches = Matches::new(program, length(cx, text));
    let global = matches.program.flags.global();
    if global {
        set_last(cx, regexp, 0)?;
    }
    let mut first = true;
    let next = |matches: &mut Matches| -> Result<Option<Range<usize>>, Halt> {
        if global {
            return matches.next_global(cx, text);
        }
        if !std::mem::take(&mut first) {
            return Ok(None);
        }
        // This may run code of the program, which may make it another regular expression.
        let Some((range, program)) = matched(cx, regexp, text)? else {
            return Ok(None);
        };
        matches.program = program;
        captures(cx, &mut matches.groups)?;
        Ok(Some(range))
    };
    if cx.is_callable(by) {
        replace_by_calls(cx, text, by, matches, next)
    } else {
        replace_by_template(cx, text, by, matches, next)
    }
}

/// The new text is written as the matches are found: no code of the program runs between them.
fn replace_by_template<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    text: Local<'s>,
    template: Local,
    mut matches: Matches,
    mut next: impl FnMut(&mut Matches) -> Result<Option<Range<usize>>, Halt>,
) -> Out<'s> {
    let template = cx.units(template);
    cx.charge(work(template.len()))?;
    let plain = !template.contains(&u16::from(b'$'));
    let (mut made, mut done, mut any) = (Made::default(), 0, false);
    while let Some(range) = next(&mut matches)? {
        if !std::mem::replace(&mut any, true) {
            made.expect(matches.text_len);
        }
        lend(cx, text, |text| {
            made.put(text.cut(done, range.start));
            if plain {
                made.put(Lent::Two(&template));
            } else {
                made.substitute(&template, text, &range, &matches);
            }
        });
        if !plain {
            cx.charge(work(template.len()))?;
        }
        done = range.end;
    }
    matches.remember(cx, text)?;
    if !any {
        return Ok(text);
    }
    lend(cx, text, |text| made.put(text.cut(done, text.len())));
    made.finish(cx)
}

/// A text being made. One that gets too long is dropped, and the program is told at the end.
#[derive(Default)]
struct Made {
    units: Vec<u16>,
    too_long: bool,
    no_memory: bool,
}

impl Made {
    /// Takes room for `len` units at once, if it can be had: most replacements leave a text about as long as it was.
    fn expect(&mut self, len: usize) {
        let _ = self.units.try_reserve(len);
    }

    fn put(&mut self, text: Lent) {
        self.too_long |= self.units.len() + text.len() > MAX_LENGTH;
        self.no_memory |= !self.too_long && self.units.try_reserve(text.len()).is_err();
        if self.too_long || self.no_memory {
            self.units = Vec::new();
            return;
        }
        match text {
            Lent::One(units) => self.units.extend(units.iter().map(|&unit| u16::from(unit))),
            Lent::Two(units) => self.units.extend_from_slice(units),
        }
    }

    /// `GetSubstitution`.
    fn substitute(&mut self, template: &[u16], text: Lent, range: &Range<usize>, matches: &Matches) {
        let (groups, names) = (&matches.groups, &matches.program.names);
        let digit = |at: usize| template.get(at).and_then(|&unit| char::from_u32(unit.into())?.to_digit(10)).map(|digit| digit as usize);
        let mut left = 0;
        while let Some(dollar) = template[left..].iter().position(|&unit| unit == u16::from(b'$')).map(|at| left + at) {
            self.put(Lent::Two(&template[left..dollar]));
            // What the `$` and the characters after it stand for, and how many they are. Two digits are a group if there
            // is one of that number, and else one digit is.
            let (part, taken) = match template.get(dollar + 1).and_then(|&unit| u8::try_from(unit).ok()) {
                Some(b'$') => (None, 2),
                Some(b'&') => (Some(range.clone()), 2),
                Some(b'`') => (Some(0..range.start), 2),
                Some(b'\'') => (Some(range.end..text.len()), 2),
                Some(b'0'..=b'9') => {
                    let one = digit(dollar + 1).unwrap_or(0);
                    let two = digit(dollar + 2).map(|next| one * 10 + next);
                    let there = |number: &usize| (1..=groups.len()).contains(number);
                    match (two.filter(there), Some(one).filter(there)) {
                        (Some(group), _) => (Some(groups[group - 1].clone().unwrap_or(0..0)), 3),
                        (None, Some(group)) => (Some(groups[group - 1].clone().unwrap_or(0..0)), 2),
                        (None, None) => (None, 1),
                    }
                }
                Some(b'<') if !names.is_empty() => match template[dollar + 2..].iter().position(|&unit| unit == u16::from(b'>')) {
                    Some(len) => {
                        let name = &template[dollar + 2..dollar + 2 + len];
                        // Of the groups that share a name, one at most took part.
                        let mut named = names.iter().filter(|(known, _)| known.encode_utf16().eq(name.iter().copied()));
                        (Some(named.find_map(|&(_, group)| groups[group as usize - 1].clone()).unwrap_or(0..0)), 3 + len)
                    }
                    None => (None, 1),
                },
                _ => (None, 1),
            };
            match part {
                Some(range) => self.put(text.cut(range.start, range.end)),
                None => self.put(Lent::Two(&[u16::from(b'$')])),
            }
            left = dollar + taken;
        }
        self.put(Lent::Two(&template[left..]));
    }

    fn finish<'s, S: Store>(self, cx: &'s Scope<'_, S>) -> Out<'s> {
        if self.too_long {
            return Err(too_long(cx));
        }
        if self.no_memory {
            return Err(Halt::Unsupported("out of memory"));
        }
        if self.units.is_empty() {
            return cx.key_value(names::EMPTY);
        }
        cx.charge(work(self.units.len()))?;
        cx.string_units(&self.units)
    }
}

/// All matches are found before the first call, as the calls can see. They are kept in the heap, which counts them: in
/// `found` the ends of each match and of its groups, -1 for a group that took no part.
fn replace_by_calls<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    text: Local<'s>,
    by: Local<'s>,
    mut matches: Matches,
    mut next: impl FnMut(&mut Matches) -> Result<Option<Range<usize>>, Halt>,
) -> Out<'s> {
    let found = cx.array()?;
    let mut len: u32 = 0;
    let mut count: u32 = 0;
    while let Some(range) = next(&mut matches)? {
        for group in std::iter::once(&Some(range)).chain(&matches.groups) {
            let each = cx.child();
            let (start, end) = group.as_ref().map_or((-1, -1), |range| (range.start as i32, range.end as i32));
            for place in [start, end] {
                each.define(found, Key::Index(len), each.int(place), Attrs::DATA)?;
                len = len.checked_add(1).ok_or(Halt::Unsupported("too many RegExp matches"))?;
            }
        }
        count += 1;
    }
    matches.remember(cx, text)?;
    if count == 0 {
        return Ok(text);
    }
    let program = matches.program;
    let each_len = len / count;
    if each_len > 2 * 65_531 {
        return Err(Halt::Unsupported("more arguments than a call can take"));
    }
    // Where a match or a group of it is.
    let range = |at: u32| -> Result<Option<Range<usize>>, Halt> {
        let scope = cx.child();
        let end = |at: u32| -> Result<i32, Halt> { scope.to_int32(scope.get(found, Key::Index(at))?) };
        let (start, end) = (end(at)?, end(at + 1)?);
        Ok(usize::try_from(start).ok().zip(usize::try_from(end).ok()).map(|(start, end)| start..end))
    };
    let whole = |i: u32| range(i * each_len).map(Option::unwrap_or_default);

    let texts = cx.array()?;
    let (mut total, mut done) = (0usize, 0usize);
    for i in 0..count {
        let each = cx.child();
        each.charge(1)?;
        let place = whole(i)?;
        let mut args = Vec::with_capacity(each_len as usize / 2 + 3);
        for group in 0..each_len / 2 {
            each.charge(1)?;
            args.push(part(&each, text, range(i * each_len + 2 * group)?.as_ref())?);
        }
        let groups = args.len();
        args.push(each.number(place.start as f64));
        args.push(text);
        if !program.names.is_empty() {
            args.push(named(&each, &program, &args[..groups])?);
        }
        let new = each.to_string(each.call(by, each.undefined(), &args)?)?;
        // One that is too long is not kept, but the calls are all made.
        total = total.saturating_add(place.start - done).saturating_add(length(&each, new));
        if total <= MAX_LENGTH {
            each.define(texts, Key::Index(i), new, Attrs::DATA)?;
        }
        done = place.end;
    }
    let text_len = length(cx, text);
    fill(cx, total.saturating_add(text_len - done), true, |out| {
        let mut done = 0;
        for i in 0..count {
            let each = cx.child();
            each.charge(1)?;
            let place = whole(i)?;
            lend(&each, text, |text| out.put(text.cut(done, place.start)));
            lend(&each, each.get(texts, Key::Index(i))?, |new| out.put(new));
            done = place.end;
        }
        lend(cx, text, |text| out.put(text.cut(done, text_len)));
        Ok(())
    })
}

/// The object with the named groups, of `groups` with the whole match first.
fn named<'s, S: Store>(cx: &'s Scope<'_, S>, program: &Program, groups: &[Local]) -> Out<'s> {
    let object = cx.object_with(cx.null(), Class::Ordinary, 0)?;
    for (name, group) in &program.names {
        let each = cx.child();
        each.charge(1)?;
        let (key, value) = (each.key(name)?, groups[*group as usize]);
        if !each.is_undefined(value) || !each.has_own(object, key)? {
            each.define(object, key, value, Attrs::DATA)?;
        }
    }
    Ok(object)
}
