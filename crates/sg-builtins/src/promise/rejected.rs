//! Promises rejected while nothing waited for them, for the host to report (`HostPromiseRejectionTracker`).
//!
//! The host is not called; it asks. After the jobs of a turn it calls [`end_of_turn`], and if that says so it queues a task
//! that calls [`announce`]. By then the program may have added a handler, and nothing is reported. A handler that comes
//! later still is given by [`late_handlers`].
//!
//! A list names its first and last promise, and each promise the next one, in the slot that named its last reaction
//! while it was pending. So putting one on a list needs no memory.
use super::state::{is_unhandled, mark, state, unpack_provenance, value, ANNOUNCED, LAST as NEXT};
use crate::kept;
use sg_vm::{Class, Halt, Local, Scope, Store, Vm};

/// Originating realm and muted-error provenance recorded on a rejected promise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RejectionInfo {
    pub realm: u16,
    pub withheld: Option<bool>,
}

/// Reads the originating realm and muted-error flag recorded on `promise`.
pub fn rejection_info<S: Store>(cx: &Scope<'_, S>, promise: Local) -> Result<RejectionInfo, Halt> {
    let (realm, withheld) = unpack_provenance(state(cx, promise)?);
    Ok(RejectionInfo { realm, withheld })
}

// The slots of the object in the realm's register: three lists by their first and last, and two counts.
/// Rejected in this turn.
const THIS_TURN: u8 = 0;
/// Turns that ended and wait to be announced, each an object of the two slots below.
const TURNS: u8 = 2;
/// Announced, and given a handler since.
const LATE: u8 = 4;
/// How many are in the list of this turn, and how many promises were given a handler before they were announced.
const LISTED: u8 = 6;
const HANDLED: u8 = 7;

// A turn's slots.
const NEXT_TURN: u8 = 0;
const FIRST: u8 = 1;

/// Handled promises are left in the list until there are more than this, and more than the others.
const FEW: i32 = 32;

pub(super) fn install<S: Store>(cx: &Scope<'_, S>) -> Result<(), Halt> {
    if cx.is_undefined(cx.at(kept::REJECTED)) {
        let lists = cx.object_with(cx.null(), Class::Ordinary, HANDLED + 1)?;
        cx.keep(kept::REJECTED, lists);
        count(cx, LISTED, 0);
        count(cx, HANDLED, 0);
    }
    Ok(())
}

fn count<S: Store>(cx: &Scope<'_, S>, which: u8, to: i32) {
    cx.set_slot(cx.at(kept::REJECTED), which, cx.int(to));
}

fn counted<S: Store>(cx: &Scope<'_, S>, which: u8) -> Result<i32, Halt> {
    let scope = cx.child();
    scope.to_int32(scope.slot(scope.at(kept::REJECTED), which)?)
}

/// Puts `object`, whose slot `link` is for that, at the end of the list at `list`.
fn append<S: Store>(cx: &Scope<'_, S>, list: u8, link: u8, object: Local) -> Result<(), Halt> {
    let scope = cx.child();
    let lists = scope.at(kept::REJECTED);
    let last = scope.slot(lists, list + 1)?;
    if scope.is_undefined(last) {
        scope.set_slot(lists, list, object);
    } else {
        scope.set_slot(last, link, object);
    }
    scope.set_slot(lists, list + 1, object);
    Ok(())
}

fn empty<S: Store>(cx: &Scope<'_, S>, list: u8) {
    for end in [list, list + 1] {
        cx.set_slot(cx.at(kept::REJECTED), end, cx.undefined());
    }
}

/// Takes the first promise from the list that starts in `slot` of `holder`.
fn take<'s, S: Store>(cx: &'s Scope<'_, S>, holder: Local, slot: u8) -> Result<Option<Local<'s>>, Halt> {
    let promise = cx.slot(holder, slot)?;
    if cx.is_undefined(promise) {
        return Ok(None);
    }
    cx.set_slot(holder, slot, cx.slot(promise, NEXT)?);
    cx.set_slot(promise, NEXT, cx.undefined());
    Ok(Some(promise))
}

/// A promise was rejected and nothing waits for it.
pub(super) fn add<S: Store>(cx: &Scope<'_, S>, promise: Local) -> Result<(), Halt> {
    append(cx, THIS_TURN, NEXT, promise)?;
    count(cx, LISTED, counted(cx, LISTED)?.saturating_add(1));
    Ok(())
}

/// A promise in one of the lists, in this state until now, got its first handler.
pub(super) fn handled<S: Store>(cx: &Scope<'_, S>, promise: Local, was: i32) -> Result<(), Halt> {
    if was & ANNOUNCED != 0 {
        return append(cx, LATE, NEXT, promise);
    }
    let (listed, handled) = (counted(cx, LISTED)?, counted(cx, HANDLED)?.saturating_add(1));
    count(cx, HANDLED, handled);
    // A program that rejects and handles in one turn, again and again, is not to keep all of them alive.
    if handled > FEW && handled > listed / 2 {
        thin(cx)?;
    }
    Ok(())
}

/// Takes the handled promises out of the list of this turn.
fn thin<S: Store>(cx: &Scope<'_, S>) -> Result<(), Halt> {
    let scope = cx.child();
    let promise = scope.slot(scope.at(kept::REJECTED), THIS_TURN)?;
    empty(&scope, THIS_TURN);
    count(&scope, LISTED, 0);
    count(&scope, HANDLED, 0);
    while !scope.is_undefined(promise) {
        let each = scope.child();
        let next = each.slot(promise, NEXT)?;
        each.set_slot(promise, NEXT, each.undefined());
        if is_unhandled(&each, promise)? {
            add(&each, promise)?;
        }
        each.assign(promise, next);
    }
    Ok(())
}

/// The host calls this when the jobs of a turn have run. Whether promises were rejected in it that nothing waits for:
/// then the host queues a task that calls [`announce`], once for each `true`.
pub fn end_of_turn<S: Store>(vm: &Vm<S>) -> Result<bool, Halt> {
    let cx = vm.scope();
    thin(&cx)?;
    if counted(&cx, LISTED)? == 0 {
        return Ok(false);
    }
    let turn = cx.object_with(cx.null(), Class::Ordinary, FIRST + 1)?;
    cx.set_slot(turn, FIRST, cx.slot(cx.at(kept::REJECTED), THIS_TURN)?);
    append(&cx, TURNS, NEXT_TURN, turn)?;
    empty(&cx, THIS_TURN);
    count(&cx, LISTED, 0);
    Ok(true)
}

/// Hands `report` each promise of the oldest turn that was not announced yet and what it was rejected with, in the order
/// they were rejected, unless something waits for it by now. `report` may run the program's code. If it fails the
/// promises after that one stay for the next call.
pub fn announce<S: Store>(
    vm: &Vm<S>,
    mut report: impl FnMut(&Scope<'_, S>, Local, Local) -> Result<(), Halt>,
) -> Result<(), Halt> {
    let cx = vm.scope();
    let lists = cx.at(kept::REJECTED);
    let turn = cx.slot(lists, TURNS)?;
    if cx.is_undefined(turn) {
        return Ok(());
    }
    loop {
        let each = cx.child();
        let Some(promise) = take(&each, turn, FIRST)? else { break };
        if is_unhandled(&each, promise)? {
            report(&each, promise, value(&each, promise)?)?;
        }
        if is_unhandled(&each, promise)? {
            mark(&each, promise, state(&each, promise)? | ANNOUNCED);
        }
    }
    let next = cx.slot(turn, NEXT_TURN)?;
    cx.set_slot(lists, TURNS, next);
    if cx.is_undefined(next) {
        cx.set_slot(lists, TURNS + 1, next);
    }
    Ok(())
}

/// Hands `report` each announced promise that was given a handler since, and what it was rejected with.
pub fn late_handlers<S: Store>(
    vm: &Vm<S>,
    mut report: impl FnMut(&Scope<'_, S>, Local, Local) -> Result<(), Halt>,
) -> Result<(), Halt> {
    let cx = vm.scope();
    let lists = cx.at(kept::REJECTED);
    loop {
        let each = cx.child();
        let Some(promise) = take(&each, lists, LATE)? else { return Ok(()) };
        if each.is_undefined(each.slot(lists, LATE)?) {
            empty(&each, LATE);
        }
        report(&each, promise, value(&each, promise)?)?;
    }
}

/// Whether any unhandled rejections or late-handled announcements wait in the rejection tracker.
pub fn has_pending_rejections<S: Store>(vm: &Vm<S>) -> Result<bool, Halt> {
    let cx = vm.scope();
    let lists = cx.at(kept::REJECTED);
    if cx.is_undefined(lists) {
        return Ok(false);
    }
    Ok(!cx.is_undefined(cx.slot(lists, THIS_TURN)?)
        || !cx.is_undefined(cx.slot(lists, TURNS)?)
        || !cx.is_undefined(cx.slot(lists, LATE)?))
}

/// Drops all queued rejection lists without dispatching callbacks (used when tracking is turned off).
pub fn clear_rejections<S: Store>(vm: &Vm<S>) -> Result<(), Halt> {
    let cx = vm.scope();
    if cx.is_undefined(cx.at(kept::REJECTED)) {
        return Ok(());
    }
    empty(&cx, THIS_TURN);
    empty(&cx, TURNS);
    empty(&cx, LATE);
    count(&cx, LISTED, 0);
    count(&cx, HANDLED, 0);
    Ok(())
}

/// Pops and reports at most one late-handled promise from `LATE`. Returns `Ok(true)` if one was handled.
pub fn late_handler_one<S: Store>(
    vm: &Vm<S>,
    report: impl FnOnce(&Scope<'_, S>, Local, Local, RejectionInfo) -> Result<(), Halt>,
) -> Result<bool, Halt> {
    let cx = vm.scope();
    let lists = cx.at(kept::REJECTED);
    if cx.is_undefined(lists) {
        return Ok(false);
    }
    let Some(promise) = take(&cx, lists, LATE)? else { return Ok(false) };
    if cx.is_undefined(cx.slot(lists, LATE)?) {
        empty(&cx, LATE);
    }
    let info = rejection_info(&cx, promise)?;
    report(&cx, promise, value(&cx, promise)?, info)?;
    Ok(true)
}

/// Pops at most one promise from the oldest queued turn in `TURNS`, advancing past empty turns.
/// Calls `report` if still unhandled, then marks `ANNOUNCED` if still unhandled afterwards.
/// Returns `Ok(true)` if an announcement ran, `Ok(false)` when the current head turn finished (or `TURNS` is empty).
pub fn announce_one<S: Store>(
    vm: &Vm<S>,
    report: impl FnOnce(&Scope<'_, S>, Local, Local, RejectionInfo) -> Result<(), Halt>,
) -> Result<bool, Halt> {
    let cx = vm.scope();
    let lists = cx.at(kept::REJECTED);
    if cx.is_undefined(lists) {
        return Ok(false);
    }
    let turn = cx.slot(lists, TURNS)?;
    if cx.is_undefined(turn) {
        return Ok(false);
    }
    loop {
        let each = cx.child();
        let Some(promise) = take(&each, turn, FIRST)? else {
            let next = each.slot(turn, NEXT_TURN)?;
            each.set_slot(lists, TURNS, next);
            if each.is_undefined(next) {
                each.set_slot(lists, TURNS + 1, next);
            }
            return Ok(false);
        };
        if is_unhandled(&each, promise)? {
            let info = rejection_info(&each, promise)?;
            report(&each, promise, value(&each, promise)?, info)?;
            if is_unhandled(&each, promise)? {
                mark(&each, promise, state(&each, promise)? | ANNOUNCED);
            }
            return Ok(true);
        }
    }
}
