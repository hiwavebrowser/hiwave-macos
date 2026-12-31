//! `Array.fromAsync` (ECMA-262 §23.1.2.2): builds an array (or `this` constructor result) asynchronously from an
//! async iterable, sync iterable (awaiting each yielded value), or array-like object (awaiting each element),
//! optionally mapping and awaiting each item with `mapfn`.

use super::{create_at, get_at, set_length, Answer, MAX_LENGTH};
use crate::iterator::not_iterable;
use crate::message::wrong_value;
use crate::promise;
use crate::{length_of, Out};
use sg_vm::{names, Args, Class, Halt, Key, Local, NativeFn, Scope, Store};

const PROMISE: u8 = 0;
const OUT: u8 = 1;
const SOURCE: u8 = 2;
const NEXT: u8 = 3;
const MAP: u8 = 4;
const THIS_ARG: u8 = 5;
const INDEX: u8 = 6;
const LENGTH: u8 = 7;
const MODE: u8 = 8;
const REASON: u8 = 9;
const STATE_SLOTS: u8 = 10;

const ASYNC_ITER: i32 = 0;
const SYNC_ITER: i32 = 1;
const ARRAY_LIKE: i32 = 2;

pub(super) fn from_async<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let p = promise::pending(cx)?;
    match start(cx, &args, p) {
        Ok(()) => Ok(p),
        Err(Halt::Throw) => {
            let reason = cx.caught()?;
            promise::end(cx, p, Err(reason))?;
            Ok(p)
        }
        Err(halt) => Err(halt),
    }
}

fn get_method<'s, S: Store>(cx: &'s Scope<'_, S>, target: Local, key: Key) -> Result<Option<Local<'s>>, Halt> {
    let method = cx.get(target, key)?;
    if cx.is_nullish(method) {
        return Ok(None);
    }
    if !cx.is_callable(method) {
        return Err(wrong_value(cx, method, " is not a function"));
    }
    Ok(Some(method))
}

fn make_state<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    p: Local,
    out: Local,
    source: Local,
    next: Local,
    map: Local,
    this_arg: Local,
    length: Local,
    mode: i32,
) -> Out<'s> {
    let state = cx.object_with(cx.null(), Class::Ordinary, STATE_SLOTS)?;
    cx.set_slot(state, PROMISE, p);
    cx.set_slot(state, OUT, out);
    cx.set_slot(state, SOURCE, source);
    cx.set_slot(state, NEXT, next);
    cx.set_slot(state, MAP, map);
    cx.set_slot(state, THIS_ARG, this_arg);
    cx.set_slot(state, INDEX, cx.number(0.0));
    cx.set_slot(state, LENGTH, length);
    cx.set_slot(state, MODE, cx.int(mode));
    Ok(state)
}

fn start<S: Store>(cx: &Scope<'_, S>, args: &Args<'_>, p: Local) -> Result<(), Halt> {
    let (c, items, map, this_arg) = (args.this(), args.get(0), args.get(1), args.get(2));
    if !cx.is_undefined(map) && !cx.is_callable(map) {
        return Err(wrong_value(cx, map, " is not a function"));
    }
    if cx.is_nullish(items) {
        return Err(not_iterable(cx, items));
    }
    let async_method = get_method(cx, items, Key::ASYNC_ITERATOR)?;
    let (mode, method) = match async_method {
        Some(m) => (ASYNC_ITER, Some(m)),
        None => match get_method(cx, items, Key::ITERATOR)? {
            Some(m) => (SYNC_ITER, Some(m)),
            None => (ARRAY_LIKE, None),
        },
    };
    if let Some(method) = method {
        let iterator = cx.call(method, items, &[])?;
        if !cx.is_object(iterator) {
            return Err(cx.type_error("Result of the Symbol.iterator method is not an object"));
        }
        let next = cx.get(iterator, names::NEXT)?;
        if !cx.is_callable(next) {
            return Err(wrong_value(cx, next, " is not a function"));
        }
        let out = Answer::made_by(cx, c, None)?;
        let state = make_state(cx, p, out.object, iterator, next, map, this_arg, cx.undefined(), mode)?;
        return step_next(cx, state);
    }
    let array_like = cx.to_object(items)?;
    let len = length_of(cx, array_like)?;
    let out = Answer::made_by(cx, c, Some(len))?;
    let state = make_state(cx, p, out.object, array_like, cx.undefined(), map, this_arg, cx.number(len as f64), ARRAY_LIKE)?;
    step_next(cx, state)
}

fn handler<'s, S: Store>(cx: &'s Scope<'_, S>, state: Local, f: NativeFn<S>) -> Out<'s> {
    let h = cx.closure("", 1, f, false, 1)?;
    cx.set_slot(h, 0, state);
    Ok(h)
}

fn reject_direct<S: Store>(cx: &Scope<'_, S>, state: Local, reason: Local) -> Result<(), Halt> {
    promise::end(cx, cx.slot(state, PROMISE)?, Err(reason))
}

fn close_and_reject<S: Store>(cx: &Scope<'_, S>, state: Local, reason: Local) -> Result<(), Halt> {
    let mode = cx.to_int32(cx.slot(state, MODE)?)?;
    if mode == ARRAY_LIKE {
        return reject_direct(cx, state, reason);
    }
    let place = cx.vm().keep_throw();
    let closed = close(cx, cx.slot(state, SOURCE)?);
    cx.vm().put_throw(place);
    match closed? {
        Some(called) if mode == ASYNC_ITER => {
            cx.set_slot(state, REASON, reason);
            let done = handler(cx, state, on_close_settled::<S>)?;
            promise::when(cx, called, done, done)
        }
        _ => reject_direct(cx, state, reason),
    }
}

/// What the iterator's `return()` gives, if it has one and nothing is thrown there: that is left out.
fn close<'s, S: Store>(cx: &'s Scope<'_, S>, iterator: Local) -> Result<Option<Local<'s>>, Halt> {
    let called = cx.get(iterator, names::RETURN).and_then(|method| match cx.is_callable(method) {
        true => cx.call(method, iterator, &[]).map(Some),
        false => Ok(None),
    });
    match called {
        Err(Halt::Throw) => cx.caught().map(|_| None),
        called => called,
    }
}

fn on_close_settled<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let state = cx.slot(args.callee(), 0)?;
    let reason = cx.slot(state, REASON)?;
    reject_direct(cx, state, reason)?;
    Ok(cx.undefined())
}

fn on_direct_reject<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let state = cx.slot(args.callee(), 0)?;
    reject_direct(cx, state, args.get(0))?;
    Ok(cx.undefined())
}

fn on_close_reject<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let state = cx.slot(args.callee(), 0)?;
    close_and_reject(cx, state, args.get(0))?;
    Ok(cx.undefined())
}

fn finish<S: Store>(cx: &Scope<'_, S>, state: Local, k: u64) -> Result<(), Halt> {
    let out = cx.slot(state, OUT)?;
    match set_length(cx, out, k) {
        Ok(()) => promise::end(cx, cx.slot(state, PROMISE)?, Ok(out)),
        Err(Halt::Throw) => {
            let reason = cx.caught()?;
            reject_direct(cx, state, reason)
        }
        Err(halt) => Err(halt),
    }
}

fn step_next<S: Store>(cx: &Scope<'_, S>, state: Local) -> Result<(), Halt> {
    let mode = cx.to_int32(cx.slot(state, MODE)?)?;
    let k = cx.to_number(cx.slot(state, INDEX)?)? as u64;
    if mode == ARRAY_LIKE {
        let len = cx.to_number(cx.slot(state, LENGTH)?)? as u64;
        if k >= len {
            return finish(cx, state, len);
        }
        let val = match get_at(cx, cx.slot(state, SOURCE)?, k) {
            Ok(v) => v,
            Err(Halt::Throw) => {
                let reason = cx.caught()?;
                return reject_direct(cx, state, reason);
            }
            Err(halt) => return Err(halt),
        };
        let on_ok = handler(cx, state, on_value_ready::<S>)?;
        let on_err = handler(cx, state, on_direct_reject::<S>)?;
        return promise::when(cx, val, on_ok, on_err);
    }
    if k >= MAX_LENGTH {
        let err = cx.type_error("Invalid array length");
        return match err {
            Halt::Throw => {
                let reason = cx.caught()?;
                close_and_reject(cx, state, reason)
            }
            other => Err(other),
        };
    }
    let next_res = match cx.call(cx.slot(state, NEXT)?, cx.slot(state, SOURCE)?, &[]) {
        Ok(v) => v,
        Err(Halt::Throw) => {
            let reason = cx.caught()?;
            return reject_direct(cx, state, reason);
        }
        Err(halt) => return Err(halt),
    };
    if mode == ASYNC_ITER {
        let on_ok = handler(cx, state, on_async_step::<S>)?;
        let on_err = handler(cx, state, on_direct_reject::<S>)?;
        return promise::when(cx, next_res, on_ok, on_err);
    }
    // Sync iterator: inspect step synchronously, then await its value (closing iterator on rejection).
    match inspect_step(cx, state, next_res, k) {
        Ok(None) => Ok(()),
        Ok(Some(val)) => {
            let on_ok = handler(cx, state, on_value_ready::<S>)?;
            let on_err = handler(cx, state, on_close_reject::<S>)?;
            promise::when(cx, val, on_ok, on_err)
        }
        Err(Halt::Throw) => {
            let reason = cx.caught()?;
            reject_direct(cx, state, reason)
        }
        Err(halt) => Err(halt),
    }
}

fn inspect_step<'s, S: Store>(cx: &'s Scope<'_, S>, state: Local, result: Local, k: u64) -> Result<Option<Local<'s>>, Halt> {
    if !cx.is_object(result) {
        return Err(cx.type_error("Iterator result is not an object"));
    }
    if cx.to_boolean(cx.get(result, names::DONE)?) {
        finish(cx, state, k)?;
        return Ok(None);
    }
    cx.get(result, names::VALUE).map(Some)
}

fn on_async_step<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let state = cx.slot(args.callee(), 0)?;
    let k = cx.to_number(cx.slot(state, INDEX)?)? as u64;
    match inspect_step(cx, state, args.get(0), k) {
        Ok(None) => Ok(cx.undefined()),
        Ok(Some(val)) => {
            apply_map_and_store(cx, state, val, k)?;
            Ok(cx.undefined())
        }
        Err(Halt::Throw) => {
            let reason = cx.caught()?;
            reject_direct(cx, state, reason)?;
            Ok(cx.undefined())
        }
        Err(halt) => Err(halt),
    }
}

fn on_value_ready<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let state = cx.slot(args.callee(), 0)?;
    let k = cx.to_number(cx.slot(state, INDEX)?)? as u64;
    apply_map_and_store(cx, state, args.get(0), k)?;
    Ok(cx.undefined())
}

fn apply_map_and_store<S: Store>(cx: &Scope<'_, S>, state: Local, value: Local, k: u64) -> Result<(), Halt> {
    let map = cx.slot(state, MAP)?;
    if cx.is_undefined(map) {
        return store_and_advance(cx, state, value, k);
    }
    let this_arg = cx.slot(state, THIS_ARG)?;
    let mapped = match cx.call(map, this_arg, &[value, cx.number(k as f64)]) {
        Ok(v) => v,
        Err(Halt::Throw) => {
            let reason = cx.caught()?;
            return close_and_reject(cx, state, reason);
        }
        Err(halt) => return Err(halt),
    };
    let on_ok = handler(cx, state, on_mapped_ready::<S>)?;
    let on_err = handler(cx, state, on_close_reject::<S>)?;
    promise::when(cx, mapped, on_ok, on_err)
}

fn on_mapped_ready<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let state = cx.slot(args.callee(), 0)?;
    let k = cx.to_number(cx.slot(state, INDEX)?)? as u64;
    store_and_advance(cx, state, args.get(0), k)?;
    Ok(cx.undefined())
}

fn store_and_advance<S: Store>(cx: &Scope<'_, S>, state: Local, value: Local, k: u64) -> Result<(), Halt> {
    let out = cx.slot(state, OUT)?;
    match create_at(cx, out, k, value) {
        Ok(()) => {
            cx.set_slot(state, INDEX, cx.number((k + 1) as f64));
            step_next(cx, state)
        }
        Err(Halt::Throw) => {
            let reason = cx.caught()?;
            close_and_reject(cx, state, reason)
        }
        Err(halt) => Err(halt),
    }
}
