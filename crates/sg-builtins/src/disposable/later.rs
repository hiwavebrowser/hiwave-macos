//! `AsyncDisposableStack.prototype.disposeAsync`: goes through the resources and waits for what each function returns.
//!
//! Between two of them it is an object no program sees, which the two functions that `await` calls have in slot 0. Every
//! turn starts from that object, so a stack of any size takes no native stack.
use super::{call, AT_ONCE, EACH, RESOURCES};
use crate::error::suppress;
use crate::promise::{end, pending, when};
use crate::Out;
use sg_vm::{Args, Class, Halt, Key, Local, Scope, Store};

/// The array of resources, how many elements of it are left, and the promise for the end of it all.
const ARRAY: u8 = 0;
const LEFT: u8 = 1;
const PROMISE: u8 = 2;
/// A one-element list of what was thrown: `undefined` while nothing was, since a program may throw `undefined`.
const THROWN: u8 = 3;
/// Whether there was a resource with nothing to call, and whether anything was waited for: if only the first is so, the
/// end waits a turn.
const NOTHING: u8 = 4;
const WAITED: u8 = 5;
const SLOTS: u8 = 6;

pub(super) fn dispose<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let promise = pending(cx)?;
    let this = args.this();
    if !cx.is_object(this) || cx.class(this) != Class::AsyncDisposableStack {
        let error = match cx.type_error("Receiver is not an AsyncDisposableStack") {
            Halt::Throw => cx.caught()?,
            halt => return Err(halt),
        };
        end(cx, promise, Err(error))?;
        return Ok(promise);
    }
    let resources = cx.slot(this, RESOURCES)?;
    if cx.is_undefined(resources) {
        end(cx, promise, Ok(cx.undefined()))?;
        return Ok(promise);
    }
    cx.set_slot(this, RESOURCES, cx.undefined());
    let state = cx.object_with(cx.null(), Class::Ordinary, SLOTS)?;
    cx.set_slot(state, ARRAY, resources);
    cx.set_slot(state, LEFT, cx.number(cx.array_length(resources).into()));
    cx.set_slot(state, PROMISE, promise);
    go_on(cx, state)?;
    Ok(promise)
}

/// Goes on until there is something to wait for, or to the end.
fn go_on<S: Store>(cx: &Scope<'_, S>, state: Local) -> Result<(), Halt> {
    let resources = cx.slot(state, ARRAY)?;
    loop {
        let each = cx.child();
        each.charge(1)?;
        let left = each.to_number(each.slot(state, LEFT)?)? as u32;
        if left == 0 {
            return finish(&each, state);
        }
        let first = left - EACH;
        each.set_slot(state, LEFT, each.number(first.into()));
        if each.is_undefined(each.get(resources, Key::Index(first))?) {
            each.set_slot(state, NOTHING, each.boolean(true));
            continue;
        }
        let (how, done) = call(&each, resources, first)?;
        let waited = match done {
            Ok(_) if how == AT_ONCE => wait(&each, state, each.undefined()),
            Ok(value) => wait(&each, state, value),
            Err(Halt::Throw) if how == AT_ONCE => {
                // As in the language, where a promise stands between the function and the stack.
                let rejected = pending(&each)?;
                end(&each, rejected, Err(each.caught()?))?;
                wait(&each, state, rejected)
            }
            Err(halt) => Err(halt),
        };
        match waited {
            Ok(()) => return Ok(()),
            Err(Halt::Throw) => note(&each, state, each.caught()?)?,
            Err(halt) => return Err(halt),
        }
    }
}

/// Has the next turn begin when `value` is settled. An error is one of reading the value's `constructor`.
fn wait<S: Store>(cx: &Scope<'_, S>, state: Local, value: Local) -> Result<(), Halt> {
    let (fulfilled, rejected) = (cx.closure("", 1, fulfilled::<S>, false, 1)?, cx.closure("", 1, rejected::<S>, false, 1)?);
    cx.set_slot(fulfilled, 0, state);
    cx.set_slot(rejected, 0, state);
    when(cx, value, fulfilled, rejected)?;
    cx.set_slot(state, WAITED, cx.boolean(true));
    Ok(())
}

fn fulfilled<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    go_on(cx, cx.slot(args.callee(), 0)?)?;
    Ok(cx.undefined())
}

fn rejected<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let state = cx.slot(args.callee(), 0)?;
    note(cx, state, args.get(0))?;
    go_on(cx, state)?;
    Ok(cx.undefined())
}

/// An error, which hides the one before it.
fn note<S: Store>(cx: &Scope<'_, S>, state: Local, error: Local) -> Result<(), Halt> {
    let before = cx.slot(state, THROWN)?;
    let list = cx.object_with(cx.null(), Class::Ordinary, 1)?;
    if cx.is_undefined(before) {
        cx.set_slot(list, 0, error);
    } else {
        cx.set_slot(list, 0, suppress(cx, error, cx.slot(before, 0)?)?);
    }
    cx.set_slot(state, THROWN, list);
    Ok(())
}

fn finish<S: Store>(cx: &Scope<'_, S>, state: Local) -> Result<(), Halt> {
    if cx.to_boolean(cx.slot(state, NOTHING)?) && !cx.to_boolean(cx.slot(state, WAITED)?) {
        return wait(cx, state, cx.undefined());
    }
    let (promise, thrown) = (cx.slot(state, PROMISE)?, cx.slot(state, THROWN)?);
    if cx.is_undefined(thrown) {
        end(cx, promise, Ok(cx.undefined()))
    } else {
        end(cx, promise, Err(cx.slot(thrown, 0)?))
    }
}
