//! `Atomics`, on typed arrays of integers. There is one thread and no shared memory here, as on a page of Chrome's that
//! is not isolated: nothing comes between a read and a write, nobody waits, and waiting is an error.
//!
//! Converting an argument can run code of the program, which can shorten or detach the array's buffer. So the array is
//! asked again after the last one.
use crate::message::complain;
use crate::promise::{new_promise, resolve_promise};
use crate::typed::detached_error;
use crate::{built, global, kept, members, Out};
use sg_vm::{to_int32, Args, Attrs, Class, Halt, Key, Kind, Local, Scope, Store};

const W_BYTES: u8 = 0;
const W_OFFSET: u8 = 1;
const W_PROMISE: u8 = 2;
const W_DONE: u8 = 3;

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let atomics = cx.object()?;
    let functions = [
        built("load", 2, load::<S>),
        built("store", 3, store::<S>),
        built("add", 3, add::<S>),
        built("sub", 3, sub::<S>),
        built("and", 3, and::<S>),
        built("or", 3, or::<S>),
        built("xor", 3, xor::<S>),
        built("exchange", 3, exchange::<S>),
        built("compareExchange", 4, compare_exchange::<S>),
        built("isLockFree", 1, is_lock_free::<S>),
        built("wait", 4, wait::<S>),
        built("waitAsync", 4, wait_async::<S>),
        built("notify", 3, notify::<S>),
        built("pause", 0, pause::<S>),
    ];
    members(&cx, atomics, &functions)?;
    cx.define(atomics, Key::TO_STRING_TAG, cx.string("Atomics")?, Attrs::CONFIGURABLE)?;
    global(&cx, "Atomics", atomics)
}

/// Element `index`, if `length` elements have it.
fn checked<S: Store>(cx: &Scope<'_, S>, index: f64, length: u64) -> Result<u32, Halt> {
    if (0.0..length as f64).contains(&index) {
        Ok(index as u32)
    } else {
        Err(cx.range_error("Invalid atomic access index"))
    }
}

/// The first two arguments: a typed array of integers, and an element it has before the index is converted. `method` is
/// the name an error gives the method.
fn element<'s, S: Store>(cx: &Scope<'_, S>, args: &Args<'s>, method: &str) -> Result<(Local<'s>, u32), Halt> {
    use Class::{BigInt64Array, BigUint64Array, Int16Array, Int32Array, Int8Array, Uint16Array, Uint32Array, Uint8Array};
    let array = args.get(0);
    if !cx.is_object(array)
        || !matches!(cx.class(array), Uint8Array | Int8Array | Uint16Array | Int16Array | Uint32Array | Int32Array | BigInt64Array | BigUint64Array)
    {
        return Err(complain(cx, "", array, " is not an integer typed array."));
    }
    let view = cx.view(array).ok_or_else(|| detached_error(cx, method))?;
    Ok((array, checked(cx, cx.to_integer(args.get(1))?, view.length)?))
}

/// What the element holds, once nothing of the program runs any more: it must still be there.
fn held<'s, S: Store>(cx: &'s Scope<'_, S>, (array, i): (Local, u32), method: &str) -> Out<'s> {
    if cx.view(array).is_none_or(|view| u64::from(i) >= view.length) {
        return Err(detached_error(cx, method));
    }
    cx.get(array, Key::Index(i))
}

fn load<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    held(cx, element(cx, &args, "Atomics.load")?, "Atomics.load")
}

fn store<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let at = element(cx, &args, "Atomics.store")?;
    if cx.class(at.0).is_bigint_typed() {
        let bi = cx.to_bigint_bits(args.get(2))?;
        let ret = cx.bits_to_bigint(cx.class(at.0), bi)?;
        held(cx, at, "Atomics.store")?;
        cx.put_bigint_bits(at.0, at.1, bi);
        return Ok(ret);
    }
    let value = cx.to_integer(args.get(2))?;
    held(cx, at, "Atomics.store")?;
    cx.put_number(at.0, at.1, value);
    // The answer is not what the element holds now.
    Ok(cx.number(value))
}

/// Puts what `change` makes of the element and the third argument in the element's place, and answers with what was
/// there. The kinds differ only in how many of the low bits they keep, which writing sees to.
fn exchanging<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    args: &Args<'s>,
    method: &str,
    change: fn(i32, i32) -> i32,
    change64: fn(u64, u64) -> u64,
) -> Out<'s> {
    let at = element(cx, args, method)?;
    if cx.class(at.0).is_bigint_typed() {
        let operand = cx.to_bigint_bits(args.get(2))?;
        let old = held(cx, at, method)?;
        let old_bits = cx.bigint_to_bits(old);
        cx.put_bigint_bits(at.0, at.1, change64(old_bits, operand));
        return Ok(old);
    }
    let operand = to_int32(cx.to_integer(args.get(2))?);
    let old = held(cx, at, method)?;
    cx.put_number(at.0, at.1, change(to_int32(cx.to_number(old)?), operand).into());
    Ok(old)
}

fn add<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    exchanging(cx, &args, "Atomics.add", i32::wrapping_add, u64::wrapping_add)
}

fn sub<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    exchanging(cx, &args, "Atomics.sub", i32::wrapping_sub, u64::wrapping_sub)
}

fn and<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    exchanging(cx, &args, "Atomics.and", |old, operand| old & operand, |old, operand| old & operand)
}

fn or<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    exchanging(cx, &args, "Atomics.or", |old, operand| old | operand, |old, operand| old | operand)
}

fn xor<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    exchanging(cx, &args, "Atomics.xor", |old, operand| old ^ operand, |old, operand| old ^ operand)
}

fn exchange<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    exchanging(cx, &args, "Atomics.exchange", |_, operand| operand, |_, operand| operand)
}

fn compare_exchange<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    // Chrome's errors have this name here.
    const NAME: &str = "Atomics.store";
    let at = element(cx, &args, NAME)?;
    if cx.class(at.0).is_bigint_typed() {
        let expected = cx.to_bigint_bits(args.get(2))?;
        let replacement = cx.to_bigint_bits(args.get(3))?;
        let old = held(cx, at, NAME)?;
        if cx.bigint_to_bits(old) == expected {
            cx.put_bigint_bits(at.0, at.1, replacement);
        }
        return Ok(old);
    }
    let expected = to_int32(cx.to_integer(args.get(2))?);
    let replacement = cx.to_integer(args.get(3))?;
    let old = held(cx, at, NAME)?;
    // Only the bits that an element has are compared.
    let unused = 32 - 8 * cx.class(at.0).element_size().unwrap_or(4);
    if to_int32(cx.to_number(old)?) << unused == expected << unused {
        cx.put_number(at.0, at.1, replacement);
    }
    Ok(old)
}

fn is_lock_free<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    // Chrome checks the number itself, so 4.9 is false.
    let size = cx.to_number(args.get(0))?;
    Ok(cx.boolean([1.0, 2.0, 4.0, 8.0].contains(&size)))
}

// ---- waiting ----

/// The first argument of the functions for waiting: `Int32Array` or `BigInt64Array`.
fn waitable<'s, S: Store>(cx: &Scope<'_, S>, args: &Args<'s>, method: &str) -> Out<'s> {
    let array = args.get(0);
    if !cx.is_object(array) || !matches!(cx.class(array), Class::Int32Array | Class::BigInt64Array) {
        return Err(complain(cx, "", array, " is not an int32 or BigInt64 typed array."));
    }
    if cx.view(array).is_none() {
        return Err(detached_error(cx, method));
    }
    Ok(array)
}

/// Whether `array`'s backing buffer is a `SharedArrayBuffer`.
fn is_shared<S: Store>(cx: &Scope<'_, S>, array: Local) -> Result<bool, Halt> {
    let buffer = cx.slot(array, 1)?;
    Ok(cx.is_object(buffer) && cx.class(buffer) == Class::SharedArrayBuffer)
}

/// Converts the timeout argument of `Atomics.wait` / `Atomics.waitAsync` (ECMA-262 §25.4.14 step 8).
fn wait_timeout<S: Store>(cx: &Scope<'_, S>, value: Local) -> Result<f64, Halt> {
    if cx.is_undefined(value) {
        return Ok(f64::INFINITY);
    }
    let n = cx.to_number(value)?;
    if n.is_nan() {
        Ok(f64::INFINITY)
    } else {
        Ok(n.max(0.0))
    }
}

/// Checks `array` is a shared `Int32Array`/`BigInt64Array`, converts `(index, value, timeout)`, and returns
/// `(byte_offset, matches_expected, timeout)`.
fn prepare_wait<S: Store>(cx: &Scope<'_, S>, args: &Args<'_>, method: &str) -> Result<(u64, bool, f64), Halt> {
    let array = waitable(cx, args, method)?;
    if !is_shared(cx, array)? {
        return Err(complain(cx, "", array, " is not a shared typed array."));
    }
    let view = cx.view(array).ok_or_else(|| detached_error(cx, method))?;
    let idx = checked(cx, cx.to_integer(args.get(1))?, view.length)?;
    let matches = if cx.class(array).is_bigint_typed() {
        let expected = cx.to_bigint_bits(args.get(2))?;
        let timeout = wait_timeout(cx, args.get(3))?;
        let cur = cx.bigint_to_bits(cx.get(array, Key::Index(idx))?);
        let elem_size = u64::from(cx.class(array).element_size().unwrap_or(8));
        return Ok((view.offset + u64::from(idx) * elem_size, cur == expected, timeout));
    } else {
        let expected = to_int32(cx.to_integer(args.get(2))?);
        let timeout = wait_timeout(cx, args.get(3))?;
        let cur = to_int32(cx.to_number(cx.get(array, Key::Index(idx))?)?);
        (cur == expected, timeout)
    };
    let elem_size = u64::from(cx.class(array).element_size().unwrap_or(4));
    Ok((view.offset + u64::from(idx) * elem_size, matches.0, matches.1))
}

fn wait<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (_, matches, timeout) = prepare_wait(cx, &args, "Atomics.wait")?;
    if !matches {
        return cx.string("not-equal");
    }
    if timeout == 0.0 || timeout.is_finite() {
        return cx.string("timed-out");
    }
    Err(cx.type_error("Atomics.wait cannot be called in this context"))
}

fn wait_async<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    // Chrome's detached-buffer error names `Atomics.wait` here too.
    let (byte_offset, matches, timeout) = prepare_wait(cx, &args, "Atomics.wait")?;
    let out = cx.object()?;
    if !matches {
        cx.define(out, cx.key("async")?, cx.boolean(false), Attrs::DATA)?;
        cx.define(out, cx.key("value")?, cx.string("not-equal")?, Attrs::DATA)?;
        return Ok(out);
    }
    if timeout == 0.0 {
        cx.define(out, cx.key("async")?, cx.boolean(false), Attrs::DATA)?;
        cx.define(out, cx.key("value")?, cx.string("timed-out")?, Attrs::DATA)?;
        return Ok(out);
    }
    let promise = new_promise(cx)?;
    let waiters = cx.at(kept::ATOMICS_WAITERS);
    let entry = cx.object_with(cx.null(), Class::Ordinary, 4)?;
    let bytes = cx.slot(args.get(0), 0)?;
    cx.set_slot(entry, W_BYTES, bytes);
    cx.set_slot(entry, W_OFFSET, cx.number(byte_offset as f64));
    cx.set_slot(entry, W_PROMISE, promise);
    cx.set_slot(entry, W_DONE, cx.boolean(false));
    let len = cx.array_length(waiters);
    cx.define(waiters, Key::Index(len), entry, Attrs::DATA)?;
    cx.define(out, cx.key("async")?, cx.boolean(true), Attrs::DATA)?;
    cx.define(out, cx.key("value")?, promise, Attrs::DATA)?;
    Ok(out)
}

/// Wakes up to `count` async waiters on `(bytes, byte_offset)` (or returns `0` for non-shared arrays).
fn notify<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let array = waitable(cx, &args, "Atomics.notify")?;
    let index = cx.to_integer(args.get(1))?;
    // Here the length is the one after the conversion.
    let view = cx.view(array);
    let idx = checked(cx, index, view.map_or(0, |v| v.length))?;
    let count = if cx.is_undefined(args.get(2)) {
        f64::INFINITY
    } else {
        cx.to_integer(args.get(2))?.max(0.0)
    };
    let Some(view) = view else {
        return Ok(cx.number(0.0));
    };
    if !is_shared(cx, array)? || count == 0.0 {
        return Ok(cx.number(0.0));
    }
    let elem_size = u64::from(cx.class(array).element_size().unwrap_or(4));
    let byte_offset = (view.offset + u64::from(idx) * elem_size) as f64;
    let bytes = cx.slot(array, 0)?;
    let waiters = cx.at(kept::ATOMICS_WAITERS);
    let len = cx.array_length(waiters);
    let mut woken = 0u64;
    let ok_str = cx.string("ok")?;
    for i in 0..len {
        if (woken as f64) >= count {
            break;
        }
        let entry = cx.get(waiters, Key::Index(i))?;
        if !cx.is_object(entry) || cx.to_boolean(cx.slot(entry, W_DONE)?) {
            continue;
        }
        let w_bytes = cx.slot(entry, W_BYTES)?;
        let w_offset = cx.to_number(cx.slot(entry, W_OFFSET)?)?;
        if cx.same(w_bytes, bytes) && w_offset == byte_offset {
            cx.set_slot(entry, W_DONE, cx.boolean(true));
            let promise = cx.slot(entry, W_PROMISE)?;
            resolve_promise(cx, promise, ok_str)?;
            woken += 1;
        }
    }
    Ok(cx.number(woken as f64))
}

/// A hint to the processor. Nothing is converted.
fn pause<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let times = args.get(0);
    let known = match cx.kind(times) {
        Kind::Undefined | Kind::Int32 => true,
        Kind::Double => cx.to_number(times)?.fract() == 0.0,
        _ => false,
    };
    if known {
        Ok(cx.undefined())
    } else {
        Err(cx.type_error("Atomics.pause argument must be undefined or an integer"))
    }
}
