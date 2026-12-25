//! `Promise.all`, `allSettled`, `any` and `race`.
//!
//! They wait for each element through functions a program may see: `C.resolve(element).then(...)` can be the program's
//! own. So each function answers the first call only, and the last of them to be called settles the result.
use super::state::caught;
use super::{invoke_then, on_object, Capability};
use crate::error::aggregate_of;
use crate::iterator::Iteration;
use crate::Out;
use sg_vm::{Args, Attrs, Class, Halt, Key, Local, NativeFn, Scope, Store};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    All,
    AllSettled,
    Any,
    Race,
}

/// Chrome's limit: one element more closes the iterator and rejects. `race` keeps nothing and has none.
const MOST: u32 = 1_048_574;

// The slots of what the functions of one call share.
/// The array of the results so far, or of the errors.
const RESULTS: u8 = 0;
/// How many have not answered yet, and one more while the elements are still being read.
const LEFT: u8 = 1;
/// The function that is given the array, or the error made of it.
const SETTLE: u8 = 2;

// The slots of one element's function.
/// What it shares with the others, `undefined` once it was called.
const SHARED: u8 = 0;
const INDEX: u8 = 1;
/// `allSettled` gives two functions for an element, and the call of one uses up the other.
const OTHER: u8 = 2;

pub(super) fn all<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    combine(cx, &args, Kind::All, "Promise.all")
}

pub(super) fn all_settled<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    combine(cx, &args, Kind::AllSettled, "Promise.allSettled")
}

pub(super) fn any<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    combine(cx, &args, Kind::Any, "Promise.any")
}

pub(super) fn race<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    combine(cx, &args, Kind::Race, "Promise.race")
}

fn combine<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, kind: Kind, method: &str) -> Out<'s> {
    let c = on_object(cx, args, method)?;
    let made = Capability::new(cx, c)?;
    let (resolve, reject) = made.functions(cx)?;
    let end = each(cx, c, args.get(0), kind, (resolve, reject)).map(|()| cx.undefined());
    if let Err(reason) = caught(cx, end)? {
        cx.call(reject, cx.undefined(), &[reason])?;
    }
    Ok(made.promise)
}

/// Waits for each element. An error is what the result is rejected with.
fn each<S: Store>(
    cx: &Scope<'_, S>,
    c: Local,
    items: Local,
    kind: Kind,
    (resolve, reject): (Local, Local),
) -> Result<(), Halt> {
    let cx = cx.child();
    let promise_resolve = cx.get_named(c, "resolve")?;
    if !cx.is_callable(promise_resolve) {
        return Err(cx.type_error("resolve is not a function"));
    }
    let shared = cx.object_with(cx.null(), Class::Ordinary, SETTLE + 1)?;
    cx.set_slot(shared, RESULTS, cx.array()?);
    cx.set_slot(shared, LEFT, cx.int(if sg_vm::fault(1) { 0 } else { 1 }));
    cx.set_slot(shared, SETTLE, if kind == Kind::Any { reject } else { resolve });
    let items = Iteration::open(&cx, items)?;
    let mut index = 0;
    loop {
        let turn = cx.child();
        let Some(item) = items.step(&turn)? else { break };
        let wait = || {
            if kind != Kind::Race {
                if index == MOST + u32::from(sg_vm::fault(5)) {
                    let method = if kind == Kind::Any { "any" } else { "all" };
                    return Err(turn.range_error(&format!("Too many elements passed to Promise.{method}")));
                }
                put(&turn, shared, index, turn.undefined())?;
            }
            let promise_resolve = if sg_vm::fault(7) { turn.get_named(c, "resolve")? } else { promise_resolve };
            let promise = turn.call(promise_resolve, c, &[item])?;
            let handlers = match kind {
                Kind::All => [element(&turn, shared, index, fulfilled::<S>)?, reject],
                Kind::Any => [resolve, element(&turn, shared, index, failed::<S>)?],
                Kind::Race => [resolve, reject],
                Kind::AllSettled => {
                    let one = element(&turn, shared, index, settled_well::<S>)?;
                    let other = element(&turn, shared, index, settled_badly::<S>)?;
                    turn.set_slot(one, OTHER, other);
                    turn.set_slot(other, OTHER, one);
                    [one, other]
                }
            };
            if kind != Kind::Race {
                count(&turn, shared, 1)?;
            }
            invoke_then(&turn, promise, &handlers).map(|_| ())
        };
        if let Err(halt) = wait() {
            return Err(if sg_vm::fault(4) { halt } else { items.close(&turn, halt) });
        }
        // `race` has no limit and does not use it.
        index = index.saturating_add(1);
    }
    if kind == Kind::Race || count(&cx, shared, -1)? > 0 {
        return Ok(());
    }
    let results = cx.slot(shared, RESULTS)?;
    if kind == Kind::Any {
        return Err(cx.throw(all_rejected(&cx, results)?));
    }
    cx.call(resolve, cx.undefined(), &[results]).map(|_| ())
}

fn put<S: Store>(cx: &Scope<'_, S>, shared: Local, index: u32, value: Local) -> Result<(), Halt> {
    let scope = cx.child();
    let results = scope.slot(shared, RESULTS)?;
    scope.define(results, Key::Index(index), value, Attrs::DATA)
}

/// Adds `more` to how many are left, and says how many that are.
fn count<S: Store>(cx: &Scope<'_, S>, shared: Local, more: i32) -> Result<i32, Halt> {
    let scope = cx.child();
    // No more than `MOST` and one, so it cannot overflow.
    let left = scope.to_int32(scope.slot(shared, LEFT)?)?.saturating_add(more);
    scope.set_slot(shared, LEFT, scope.int(left));
    Ok(left)
}

fn element<'s, S: Store>(cx: &'s Scope<'_, S>, shared: Local, index: u32, f: NativeFn<S>) -> Out<'s> {
    let function = cx.closure("", 1, f, false, OTHER + 1)?;
    cx.set_slot(function, SHARED, shared);
    cx.set_slot(function, INDEX, cx.number(index.into()));
    Ok(function)
}

/// The first call of an element's function: puts `result` in its place. `Some` is the array when it was the last.
fn answer<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    args: &Args<'s>,
    result: impl FnOnce() -> Out<'s>,
) -> Result<Option<(Local<'s>, Local<'s>)>, Halt> {
    let function = args.callee();
    let shared = cx.slot(function, SHARED)?;
    if cx.is_undefined(shared) {
        return Ok(None);
    }
    let other = cx.slot(function, OTHER)?;
    if !sg_vm::fault(3) {
        cx.set_slot(function, SHARED, cx.undefined());
    }
    if !sg_vm::fault(2) && !cx.is_undefined(other) {
        cx.set_slot(other, SHARED, cx.undefined());
    }
    put(cx, shared, if sg_vm::fault(8) { 0 } else { cx.to_uint32(cx.slot(function, INDEX)?)? }, result()?)?;
    if count(cx, shared, -1)? > 0 {
        return Ok(None);
    }
    Ok(Some((cx.slot(shared, SETTLE)?, cx.slot(shared, RESULTS)?)))
}

/// In Chrome the element's function gives nothing back, whatever `resolve` returns.
fn resolve_with<'s, S: Store>(cx: &'s Scope<'_, S>, last: Option<(Local<'s>, Local<'s>)>) -> Out<'s> {
    if let Some((resolve, results)) = last {
        let back = cx.call(resolve, cx.undefined(), &[results])?;
        if sg_vm::fault(6) {
            return Ok(back);
        }
    }
    Ok(cx.undefined())
}

fn fulfilled<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    resolve_with(cx, answer(cx, &args, || Ok(args.get(0)))?)
}

fn settled_well<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    resolve_with(cx, answer(cx, &args, || outcome(cx, "fulfilled", "value", args.get(0)))?)
}

fn settled_badly<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    resolve_with(cx, answer(cx, &args, || outcome(cx, "rejected", "reason", args.get(0)))?)
}

fn outcome<'s, S: Store>(cx: &'s Scope<'_, S>, status: &str, name: &str, value: Local) -> Out<'s> {
    let outcome = cx.object()?;
    cx.define(outcome, cx.key("status")?, cx.string(status)?, Attrs::DATA)?;
    cx.define(outcome, cx.key(name)?, value, Attrs::DATA)?;
    Ok(outcome)
}

fn failed<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if let Some((reject, errors)) = answer(cx, &args, || Ok(args.get(0)))? {
        cx.call(reject, cx.undefined(), &[all_rejected(cx, errors)?])?;
    }
    Ok(cx.undefined())
}

fn all_rejected<'s, S: Store>(cx: &'s Scope<'_, S>, errors: Local) -> Out<'s> {
    aggregate_of(cx, "All promises were rejected", errors)
}
