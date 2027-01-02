//! From an object to its compiled program, and from a match to what `exec` returns.
use super::{flags_of, is_ours, last, set_last, FLAGS, PROGRAM, SOURCE};
use crate::iterator::wrong_receiver;
use crate::string::cut;
use crate::string::text::{lend, length, work, Lent};
use crate::{kept, Out};
use sg_regexp::{Compiled, Flags, Matcher, Memory, Refused, Stopped, Text};
use sg_vm::{names, Args, Attrs, Class, Halt, Key, Local, Scope, Store};
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

const _: () = assert!(SOURCE == 0 && FLAGS == 1, "`Scope::regexp` fills these");

/// A regular expression ready to match.
pub(super) struct Program {
    matcher: Compiled,
    pub(super) flags: Flags,
    /// Its named groups in the order they open.
    pub(super) names: Vec<(String, u32)>,
}

struct Entry {
    /// Its place in the list, and above that how many were made before it: no two programs have the same.
    number: u64,
    source: Box<[u16]>,
    program: Rc<Program>,
    /// When it was last looked for.
    used: u64,
}

/// The programs compiled last, whatever object they were compiled for, and what a match works in. An object knows its
/// program by number; if that is gone, it is compiled anew.
#[derive(Default)]
pub(super) struct Programs {
    entries: RefCell<Vec<Option<Entry>>>,
    made: Cell<u64>,
    clock: Cell<u64>,
    memory: RefCell<Memory>,
    pub(super) last: RefCell<Vec<(u16, last::Last)>>,
}

/// How many programs are kept, and how many units of pattern in all (a longer one is kept alone).
const MOST: usize = 256;
const MOST_TEXT: usize = 1 << 20;

impl Programs {
    fn tick(&self) -> u64 {
        self.clock.set(self.clock.get() + 1);
        self.clock.get()
    }

    /// `number` is NaN for an object that has none.
    fn by_number(&self, number: f64) -> Option<Rc<Program>> {
        let mut entries = self.entries.borrow_mut();
        let entry = entries.get_mut(number as usize % MOST)?.as_mut().filter(|entry| entry.number as f64 == number)?;
        entry.used = self.tick();
        Some(entry.program.clone())
    }

    fn by_text(&self, source: &[u16], flags: Flags) -> Option<(u64, Rc<Program>)> {
        let mut entries = self.entries.borrow_mut();
        let entry = entries.iter_mut().flatten().find(|entry| entry.program.flags == flags && *entry.source == *source)?;
        entry.used = self.tick();
        Some((entry.number, entry.program.clone()))
    }

    /// Keeps a program, and those used last as far as there is room.
    fn add(&self, source: &[u16], program: Rc<Program>) -> u64 {
        let mut entries = self.entries.borrow_mut();
        let used = self.tick();
        self.made.set(self.made.get() + 1);
        loop {
            let text: usize = entries.iter().flatten().map(|entry| entry.source.len()).sum();
            if text == 0 || text + source.len() <= MOST_TEXT {
                let free = entries.iter().position(Option::is_none).unwrap_or(entries.len());
                if free < MOST {
                    let number = self.made.get() * MOST as u64 + free as u64;
                    let entry = Some(Entry { number, source: source.into(), program, used });
                    match entries.get_mut(free) {
                        Some(place) => *place = entry,
                        None => entries.push(entry),
                    }
                    return number;
                }
            }
            if let Some(oldest) = entries.iter_mut().filter(|entry| entry.is_some()).min_by_key(|entry| entry.as_ref().map(|entry| entry.used)) {
                *oldest = None;
            }
        }
    }
}

pub(super) fn programs<'v, S: Store>(cx: &Scope<'v, S>) -> Result<&'v Programs, Halt> {
    cx.attached().ok_or(Halt::Unsupported("a regular expression without the library"))
}

/// Whether `source` is a regular expression with these flags.
pub(super) fn check<S: Store>(cx: &Scope<'_, S>, source: Local, flags: Flags) -> Result<Result<(), Refused>, Halt> {
    let programs = programs(cx)?;
    // The syntax check reads a pattern a few times over.
    cx.charge(work(length(cx, source)).saturating_mul(16))?;
    let units = cx.units(source);
    // What was compiled has been checked.
    let known = programs.by_text(&units, flags).is_some();
    Ok(if known { Ok(()) } else { sg_regexp::check(&units, flags).map(|_| ()) })
}

/// The program of `regexp`, compiled if it has none that is still kept.
pub(super) fn program<S: Store>(cx: &Scope<'_, S>, regexp: Local) -> Result<Rc<Program>, Halt> {
    let scope = cx.child();
    let programs = programs(&scope)?;
    if let Some(program) = programs.by_number(scope.to_number(scope.slot(regexp, PROGRAM)?)?) {
        return Ok(program);
    }
    let (source, flags) = (scope.slot(regexp, SOURCE)?, flags_of(&scope, regexp)?);
    scope.charge(work(length(&scope, source)).saturating_mul(64))?;
    let units = scope.units(source);
    let (number, program) = match programs.by_text(&units, flags) {
        Some(found) => found,
        None => {
            // It was a regular expression when the object was made: what is refused now is this engine's own limit.
            let refused = |_| Halt::Unsupported("this regular expression");
            let checked = sg_regexp::check(&units, flags).map_err(refused)?;
            let matcher = Compiled::compile(&units, flags).map_err(refused)?;
            let names = checked.names.into_iter().map(|(name, group)| (String::from_utf16_lossy(&name), group)).collect();
            let program = Rc::new(Program { matcher, flags, names });
            (programs.add(&units, program.clone()), program)
        }
    };
    scope.set_slot(regexp, PROGRAM, scope.number(number as f64));
    Ok(program)
}

/// The first match in `text` from unit `start` on, or with `sticky` the one there. [`captures`] gives its groups until the
/// next one, and it is not remembered.
pub(super) fn find<S: Store>(cx: &Scope<'_, S>, program: &Program, text: Local, start: usize, sticky: bool) -> Result<Option<Range<usize>>, Halt> {
    let mut memory = programs(cx)?.memory.borrow_mut();
    let found = lend(cx, text, |text| {
        let text = match text {
            Lent::One(units) => Text::OneByte(units),
            Lent::Two(units) if program.flags.reads_code_points() => Text::CodePoints(units),
            Lent::Two(units) => Text::Units(units),
        };
        program.matcher.find_as(text, start, sticky, &mut memory, &|| cx.stopped())
    });
    drop(memory);
    found.map_err(|stopped| match stopped {
        Stopped::Interrupted => Halt::Interrupted,
        // As in Chrome, whose limit is another one.
        Stopped::OutOfMemory => cx.range_error("Maximum call stack size exceeded"),
    })
}

/// Puts the groups of the match found last into `groups`.
pub(super) fn captures<S: Store>(cx: &Scope<'_, S>, groups: &mut Vec<Option<Range<usize>>>) -> Result<(), Halt> {
    groups.clear();
    groups.extend(programs(cx)?.memory.borrow().captures());
    Ok(())
}

/// Keeps a match in `text` for `RegExp.$1` and its like.
pub(super) fn record<S: Store>(cx: &Scope<'_, S>, text: Local, entry: last::Last) -> Result<(), Halt> {
    let realm = cx.active_realm_id();
    let mut last = programs(cx)?.last.borrow_mut();
    match last.iter_mut().find(|(r, _)| *r == realm) {
        Some((_, slot)) => *slot = entry,
        None => last.push((realm, entry)),
    }
    cx.keep(kept::REGEXP_SUBJECT, text);
    cx.keep(kept::REGEXP_INPUT, text);
    Ok(())
}

/// `RegExpBuiltinExec` as far as the match: `regexp` is one, `text` a string.
pub(super) fn matched<S: Store>(cx: &Scope<'_, S>, regexp: Local, text: Local) -> Result<Option<(Range<usize>, Rc<Program>)>, Halt> {
    // This may run code of the program, which may make it another regular expression.
    let from = {
        let scope = cx.child();
        scope.to_length(scope.get(regexp, names::LAST_INDEX)?)?
    };
    let program = program(cx, regexp)?;
    let moves = program.flags.global() || program.flags.sticky();
    let from = if moves { usize::try_from(from).unwrap_or(usize::MAX) } else { 0 };
    let units = length(cx, text);
    let found = if from > units { None } else { find(cx, &program, text, from, program.flags.sticky())? };
    let Some(range) = found else {
        if moves {
            set_last(cx, regexp, 0)?;
        }
        return Ok(None);
    };
    let entry = last::Last::new(range.clone(), programs(cx)?.memory.borrow().captures());
    record(cx, text, entry)?;
    if moves {
        set_last(cx, regexp, range.end as u64)?;
    }
    cx.charge(work(range.end.saturating_sub(from)))?;
    Ok(Some((range, program)))
}

pub(super) fn exec<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = args.this();
    if !is_ours(cx, this) {
        return Err(wrong_receiver(cx, this, "RegExp.prototype.exec"));
    }
    let text = cx.to_string(args.get(0))?;
    match matched(cx, this, text)? {
        Some((range, program)) => result(cx, &program, text, range),
        None => Ok(cx.null()),
    }
}

/// What `RegExpExec` found.
pub(super) enum Executed<'s> {
    /// By an `exec` of the program's: what it returned.
    Object(Local<'s>),
    /// By the realm's own, whose groups are in `Programs::memory` until the next match.
    Match(Range<usize>, Rc<Program>),
}

/// `RegExpExec(regexp, text)`: calls a custom `exec` if callable, otherwise [`matched`].
pub(super) fn executed<'s, S: Store>(cx: &'s Scope<'_, S>, regexp: Local, text: Local) -> Result<Option<Executed<'s>>, Halt> {
    let exec = cx.get(regexp, names::EXEC)?;
    if cx.is_callable(exec) && !cx.same(exec, cx.at(kept::REGEXP_EXEC)) {
        let result = cx.call(exec, regexp, &[text])?;
        if cx.is_object(result) {
            return Ok(Some(Executed::Object(result)));
        }
        if cx.same(result, cx.null()) {
            return Ok(None);
        }
        return Err(cx.type_error("RegExp exec method returned something other than an Object or null"));
    }
    if !is_ours(cx, regexp) {
        return Err(wrong_receiver(cx, regexp, "RegExp.prototype.exec"));
    }
    Ok(matched(cx, regexp, text)?.map(|(range, program)| Executed::Match(range, program)))
}

/// [`executed`], with the object that `exec` returns for a match.
pub(super) fn regexp_exec<'s, S: Store>(cx: &'s Scope<'_, S>, regexp: Local, text: Local) -> Result<Option<Local<'s>>, Halt> {
    Ok(match executed(cx, regexp, text)? {
        Some(Executed::Object(object)) => Some(object),
        Some(Executed::Match(range, program)) => Some(result(cx, &program, text, range)?),
        None => None,
    })
}

pub(super) fn test<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = args.this();
    if !cx.is_object(this) {
        return Err(wrong_receiver(cx, this, "RegExp.prototype.test"));
    }
    let text = cx.to_string(args.get(0))?;
    Ok(cx.boolean(executed(cx, this, text)?.is_some()))
}

// ---- what `exec` returns ----

/// The array for the match just found. None of the program's code runs, so the groups stay where they are.
fn result<'s, S: Store>(cx: &'s Scope<'_, S>, program: &Program, text: Local, range: Range<usize>) -> Out<'s> {
    let memory = programs(cx)?.memory.borrow();
    let groups = || std::iter::once(Some(range.clone())).chain(memory.captures());
    let part = |each: &Scope<'_, S>, to: Local, key: Key, range: Range<usize>| each.define(to, key, cut(each, text, range.start, range.end)?, Attrs::DATA);
    let array = listed(cx, groups(), part)?;
    cx.define(array, names::INDEX, cx.number(range.start as f64), Attrs::DATA)?;
    cx.define(array, names::INPUT, text, Attrs::DATA)?;
    cx.define(array, names::GROUPS, by_name(cx, program, array)?, Attrs::DATA)?;
    if program.flags.has_indices() {
        let pair = |each: &Scope<'_, S>, to: Local, key: Key, range: Range<usize>| {
            let pair = each.array_of(&[each.number(range.start as f64), each.number(range.end as f64)])?;
            each.define(to, key, pair, Attrs::DATA)
        };
        let indices = listed(cx, groups(), pair)?;
        cx.define(indices, names::GROUPS, by_name(cx, program, indices)?, Attrs::DATA)?;
        cx.define(array, names::INDICES, indices, Attrs::DATA)?;
    }
    Ok(array)
}

/// An array with a place for each group: what `put` puts there, and `undefined` for a group that took no part.
fn listed<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    groups: impl Iterator<Item = Option<Range<usize>>>,
    put: impl Fn(&Scope<'_, S>, Local, Key, Range<usize>) -> Result<(), Halt>,
) -> Out<'s> {
    let array = cx.array()?;
    for (key, group) in (0..).map(Key::Index).zip(groups) {
        let each = cx.child();
        each.charge(1)?;
        match group {
            Some(range) => put(&each, array, key, range)?,
            None => each.define(array, key, each.undefined(), Attrs::DATA)?,
        }
    }
    Ok(array)
}

/// The object with the named groups of `list`, which [`listed`] made; `undefined` if the pattern names none.
fn by_name<'s, S: Store>(cx: &'s Scope<'_, S>, program: &Program, list: Local) -> Out<'s> {
    if program.names.is_empty() {
        return Ok(cx.undefined());
    }
    let groups = cx.object_with(cx.null(), Class::Ordinary, 0)?;
    for (name, group) in &program.names {
        let each = cx.child();
        each.charge(1)?;
        let (key, value) = (each.key(name)?, each.get(list, Key::Index(*group))?);
        // Of the groups that share a name, one at most took part.
        if !each.is_undefined(value) || !each.has_own(groups, key)? {
            each.define(groups, key, value, Attrs::DATA)?;
        }
    }
    Ok(groups)
}
