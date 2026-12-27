//! What a promise is, how it is settled, and the jobs that makes.
//!
//! A pending promise has a list of [reactions](Reaction): objects that name each other by their first slot, which is
//! how jobs wait in the queue. Settling a promise hangs that list on the queue as it is. It takes the same time for one
//! reaction and for a million, allocates nothing, and cannot stop halfway; and since it calls nothing, no chain of
//! promises, however long, uses the native stack.
use super::rejected;
use crate::message::complain;
use crate::{kept, Out};
use sg_vm::{names, Args, Class, Halt, Local, Scope, Store};

/// How many slots a promise has. The last one is, by turns, the last reaction and the next promise in one of the lists of
/// [`rejected`].
pub(super) const SLOTS: u8 = 3;
/// The state, an int32: one of the three below, and the marks.
const STATE: u8 = 0;
/// What it was settled with, or the first reaction: `undefined` while there is none.
const VALUE: u8 = 1;
pub(super) const LAST: u8 = 2;

const PENDING: i32 = 0;
const FULFILLED: i32 = 1;
const REJECTED: i32 = 2;
const SETTLED: i32 = FULFILLED | REJECTED;
/// Something has waited for it (`[[PromiseIsHandled]]`).
pub(super) const HANDLED: i32 = 4;
/// The host has been told that nothing waits for it.
pub(super) const ANNOUNCED: i32 = 8;
/// The host requested notification at rejection time. A later handler
/// updates the lists only for promises actually put on them.
const TRACKED: i32 = 16;
/// Set when a page script (rather than host/embedder code) rejected the promise.
const REJECTION_KNOWN: i32 = 32;
/// Set when the rejecting script had muted/unknown error detail.
const REJECTION_MUTED: i32 = 64;
/// Bits 7..=22 hold the originating `sg_vm::RealmId` (`u16`).
const REALM_SHIFT: u32 = 7;
const PROVENANCE_MASK: i32 = REJECTION_KNOWN | REJECTION_MUTED | (0xFFFF << REALM_SHIFT);

pub(super) fn pack_provenance(realm: u16, withheld: Option<bool>) -> i32 {
    let known = match withheld {
        None => 0,
        Some(false) => REJECTION_KNOWN,
        Some(true) => REJECTION_KNOWN | REJECTION_MUTED,
    };
    known | (i32::from(realm) << REALM_SHIFT)
}

pub(super) fn unpack_provenance(state: i32) -> (u16, Option<bool>) {
    let realm = ((state >> REALM_SHIFT) & 0xFFFF) as u16;
    let withheld = if state & REJECTION_KNOWN == 0 {
        None
    } else {
        Some(state & REJECTION_MUTED != 0)
    };
    (realm, withheld)
}

// A reaction's slots. A job is a reaction whose promise is settled, or one for a thenable.
/// The promise waited for; `undefined` in a job for a thenable, and `null` in one that only calls a function.
const SOURCE: u8 = 1;
/// The handlers, `undefined` where there is none. `null` for the second: the first is a suspended function.
const ON_FULFILLED: u8 = 2;
const ON_REJECTED: u8 = 3;
/// The promise the handler's end settles; or, for one with functions of its own, the one that resolves it, and then
/// there is a slot for the one that rejects it.
const SETTLES: u8 = 4;
const REJECT: u8 = 5;

// The other slots of a job for a thenable.
const RESOLVES: u8 = 2;
const THENABLE: u8 = 3;
const THEN: u8 = 4;

/// The other slot of a job that only calls a function.
const CALLS: u8 = 2;

/// What waits for a promise.
pub(super) enum Reaction<'s> {
    /// Handlers, each callable or `undefined`, and the promise their end settles, by functions of its own if it has them.
    Handlers { fulfilled: Local<'s>, rejected: Local<'s>, settles: Local<'s>, by: Option<(Local<'s>, Local<'s>)> },
    /// A function that `await` suspended.
    Suspended(Local<'s>),
}

pub(super) fn is_promise<S: Store>(cx: &Scope<'_, S>, value: Local) -> bool {
    cx.is_object(value) && cx.class(value) == Class::Promise
}

/// Makes a new object of the class a pending promise.
pub(super) fn begin<S: Store>(cx: &Scope<'_, S>, promise: Local) {
    cx.set_slot(promise, STATE, cx.int(PENDING));
}

/// A pending promise of the realm's own `Promise`.
pub(super) fn new_promise<'s, S: Store>(cx: &'s Scope<'_, S>) -> Out<'s> {
    let promise = cx.object_with(cx.at(kept::PROMISE), Class::Promise, SLOTS)?;
    begin(cx, promise);
    Ok(promise)
}

/// The state and its marks.
pub(super) fn state<S: Store>(cx: &Scope<'_, S>, promise: Local) -> Result<i32, Halt> {
    let scope = cx.child();
    scope.to_int32(scope.slot(promise, STATE)?)
}

/// Whether a rejected promise still has nobody waiting for it.
pub(super) fn is_unhandled<S: Store>(cx: &Scope<'_, S>, promise: Local) -> Result<bool, Halt> {
    Ok(state(cx, promise)? & HANDLED == 0)
}

pub(super) fn mark<S: Store>(cx: &Scope<'_, S>, promise: Local, state: i32) {
    cx.set_slot(promise, STATE, cx.int(state));
}

/// What a settled promise was settled with.
pub(super) fn value<'s, S: Store>(cx: &'s Scope<'_, S>, promise: Local) -> Out<'s> {
    cx.slot(promise, VALUE)
}

/// Splits off an exception as a value. Whatever else ended the call goes on: neither the interrupt nor something that
/// is not built is an error a program can handle.
pub(super) fn caught<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    end: Result<Local<'s>, Halt>,
) -> Result<Result<Local<'s>, Local<'s>>, Halt> {
    match end {
        Ok(value) => Ok(Ok(value)),
        Err(Halt::Throw) => Ok(Err(cx.caught()?)),
        Err(halt) => Err(halt),
    }
}

/// `PerformPromiseThen`.
pub(super) fn then<S: Store>(cx: &Scope<'_, S>, promise: Local, reaction: Reaction) -> Result<(), Halt> {
    let scope = cx.child();
    let by_functions = matches!(reaction, Reaction::Handlers { by: Some(_), .. });
    // The one thing here that may find no memory, before anything points at it.
    let made = scope.object_with(scope.null(), Class::Ordinary, if by_functions { REJECT } else { SETTLES } + 1)?;
    scope.set_slot(made, SOURCE, promise);
    match reaction {
        Reaction::Handlers { fulfilled, rejected, settles, by } => {
            scope.set_slot(made, ON_FULFILLED, fulfilled);
            scope.set_slot(made, ON_REJECTED, rejected);
            match by {
                None => scope.set_slot(made, SETTLES, settles),
                Some((resolve, reject)) => {
                    scope.set_slot(made, SETTLES, resolve);
                    scope.set_slot(made, REJECT, reject);
                }
            }
        }
        Reaction::Suspended(function) => {
            scope.set_slot(made, ON_FULFILLED, function);
            scope.set_slot(made, ON_REJECTED, scope.null());
        }
    }
    let state = state(&scope, promise)?;
    if state & SETTLED == PENDING {
        let last = scope.slot(promise, LAST)?;
        if scope.is_undefined(last) {
            scope.set_slot(promise, VALUE, made);
        } else {
            scope.set_slot(last, 0, made);
        }
        scope.set_slot(promise, LAST, made);
    } else {
        scope.enqueue(made, made);
    }
    if state & HANDLED == 0 {
        mark(&scope, promise, state | HANDLED);
        if state & TRACKED != 0 {
            rejected::handled(&scope, promise, state)?;
        }
    }
    Ok(())
}

/// Settles a pending promise. The roots are taken first: after them nothing can fail.
fn settle<S: Store>(cx: &Scope<'_, S>, promise: Local, to: i32, value: Local) -> Result<(), Halt> {
    settle_with_provenance(cx, promise, to, value, None)
}

fn settle_with_provenance<S: Store>(
    cx: &Scope<'_, S>,
    promise: Local,
    to: i32,
    value: Local,
    provenance: Option<i32>,
) -> Result<(), Halt> {
    let scope = cx.child();
    let marks = state(&scope, promise)?;
    debug_assert_eq!(marks & SETTLED, PENDING, "a promise is settled once");
    let (first, last) = (scope.slot(promise, VALUE)?, scope.slot(promise, LAST)?);
    let track = to == REJECTED && marks & HANDLED == 0 && scope.tracks_rejections();
    let prov = if to == REJECTED {
        provenance.unwrap_or_else(|| {
            let withheld = scope.current_origin().and_then(|o| o.withheld);
            pack_provenance(scope.active_realm_id(), withheld)
        })
    } else {
        0
    };
    mark(&scope, promise, marks | to | prov | if track { TRACKED } else { 0 });
    scope.set_slot(promise, VALUE, value);
    scope.set_slot(promise, LAST, scope.undefined());
    if !scope.is_undefined(last) {
        scope.enqueue(first, last);
    } else if track {
        rejected::add(&scope, promise)?;
    }
    Ok(())
}

pub(super) fn reject<S: Store>(cx: &Scope<'_, S>, promise: Local, reason: Local) -> Result<(), Halt> {
    settle(cx, promise, REJECTED, reason)
}

/// What the function `resolve` of an executor does. A value with a `then` method is waited for in a job.
pub(super) fn resolve<S: Store>(cx: &Scope<'_, S>, promise: Local, value: Local) -> Result<(), Halt> {
    if !cx.is_object(value) {
        return settle(cx, promise, FULFILLED, value);
    }
    let scope = cx.child();
    let then = if scope.same(value, promise) {
        Err(complain(&scope, "Chaining cycle detected for promise ", promise, ""))
    } else {
        scope.get(value, names::THEN)
    };
    let then = match caught(&scope, then)? {
        Ok(then) => then,
        Err(reason) => return reject(&scope, promise, reason),
    };
    if !scope.is_callable(then) {
        return settle(&scope, promise, FULFILLED, value);
    }
    let job = scope.object_with(scope.null(), Class::Ordinary, THEN + 1)?;
    scope.set_slot(job, RESOLVES, promise);
    scope.set_slot(job, THENABLE, value);
    scope.set_slot(job, THEN, then);
    scope.enqueue(job, job);
    Ok(())
}

// The slots of the two functions an executor gets.
/// The promise, until one of the two is called: then `undefined` in both.
const PROMISE: u8 = 0;
const OTHER: u8 = 1;

/// `CreateResolvingFunctions`.
pub(super) fn resolving_pair<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    promise: Local,
) -> Result<(Local<'s>, Local<'s>), Halt> {
    fn on_resolve<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
        if let Some(promise) = take(cx, args.callee())? {
            resolve(cx, promise, args.get(0))?;
        }
        Ok(cx.undefined())
    }
    fn on_reject<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
        if let Some(promise) = take(cx, args.callee())? {
            reject(cx, promise, args.get(0))?;
        }
        Ok(cx.undefined())
    }
    let resolve = cx.closure("", 1, on_resolve::<S>, false, 2)?;
    let reject = cx.closure("", 1, on_reject::<S>, false, 2)?;
    for (one, other) in [(resolve, reject), (reject, resolve)] {
        cx.set_slot(one, PROMISE, promise);
        cx.set_slot(one, OTHER, other);
    }
    Ok((resolve, reject))
}

/// The promise one of the pair may settle, the first time either is called.
fn take<'s, S: Store>(cx: &'s Scope<'_, S>, function: Local) -> Result<Option<Local<'s>>, Halt> {
    let promise = cx.slot(function, PROMISE)?;
    if cx.is_undefined(promise) {
        return Ok(None);
    }
    let other = cx.slot(function, OTHER)?;
    for one in [function, other] {
        cx.set_slot(one, PROMISE, cx.undefined());
    }
    Ok(Some(promise))
}

/// Whether neither of the pair has been called.
pub(super) fn unused<S: Store>(cx: &Scope<'_, S>, function: Local) -> Result<bool, Halt> {
    let scope = cx.child();
    let promise = scope.slot(function, PROMISE)?;
    Ok(!scope.is_undefined(promise))
}

/// Runs one job.
pub(super) fn run<S: Store>(cx: &Scope<'_, S>, job: Local) -> Result<(), Halt> {
    let source = cx.slot(job, SOURCE)?;
    if cx.is_undefined(source) {
        return follow(cx, job);
    }
    if cx.is_nullish(source) {
        return cx.call(cx.slot(job, CALLS)?, cx.undefined(), &[]).map(|_| ());
    }
    let source_state = state(cx, source)?;
    let fulfilled = source_state & SETTLED == FULFILLED;
    let value = value(cx, source)?;
    let (on_fulfilled, on_rejected) = (cx.slot(job, ON_FULFILLED)?, cx.slot(job, ON_REJECTED)?);
    if cx.is_nullish(on_rejected) && !cx.is_undefined(on_rejected) {
        return cx.resume(on_fulfilled, value, !fulfilled);
    }
    let handler = if fulfilled { on_fulfilled } else { on_rejected };
    let source_prov = (!fulfilled).then(|| unpack_provenance(source_state));
    let (end, inherited_prov) = if !cx.is_undefined(handler) {
        let called = if let Some((_, withheld)) = source_prov {
            cx.with_origin(
                sg_vm::ScriptOrigin { name: std::rc::Rc::from(""), withheld },
                || caught(cx, cx.call(handler, cx.undefined(), &[value])),
            )?
        } else {
            caught(cx, cx.call(handler, cx.undefined(), &[value]))?
        };
        let prov = if called.is_err() {
            let withheld = cx
                .take_throw_site()
                .and_then(|s| s.origin.withheld)
                .or_else(|| cx.current_origin().and_then(|o| o.withheld))
                .or_else(|| source_prov.and_then(|(_, w)| w));
            let realm = cx.store().function_realm(cx.peek(handler)) as u16;
            Some(pack_provenance(realm, withheld))
        } else {
            None
        };
        (called, prov)
    } else if fulfilled {
        (Ok(value), None)
    } else {
        (Err(value), Some(source_state & PROVENANCE_MASK))
    };
    let settles = cx.slot(job, SETTLES)?;
    match (cx.is_callable(settles), end) {
        (false, Ok(value)) => resolve(cx, settles, value),
        (false, Err(reason)) => settle_with_provenance(cx, settles, REJECTED, reason, inherited_prov),
        // The program sees the functions of a constructor that is not the realm's own being called.
        (true, Ok(value)) => cx.call(settles, cx.undefined(), &[value]).map(|_| ()),
        (true, Err(reason)) => cx.call(cx.slot(job, REJECT)?, cx.undefined(), &[reason]).map(|_| ()),
    }
}

/// Puts a call of `function`, which must be callable, in the queue behind the jobs of promises that wait there. It gets
/// no arguments: a function of the host's keeps what it needs in slots ([`Scope::closure`]). What it throws comes out of
/// [`sg_vm::Vm::run_jobs`].
pub fn queue_call<S: Store>(cx: &Scope<'_, S>, function: Local) -> Result<(), Halt> {
    debug_assert!(cx.is_callable(function));
    let scope = cx.child();
    let job = scope.object_with(scope.null(), Class::Ordinary, CALLS + 1)?;
    scope.set_slot(job, SOURCE, scope.null());
    scope.set_slot(job, CALLS, function);
    scope.enqueue(job, job);
    Ok(())
}

/// `NewPromiseResolveThenableJob`.
fn follow<S: Store>(cx: &Scope<'_, S>, job: Local) -> Result<(), Halt> {
    let (resolve, reject) = resolving_pair(cx, cx.slot(job, RESOLVES)?)?;
    let end = cx.call(cx.slot(job, THEN)?, cx.slot(job, THENABLE)?, &[resolve, reject]);
    if let Err(reason) = caught(cx, end)? {
        cx.call(reject, cx.undefined(), &[reason])?;
    }
    Ok(())
}
