//! The methods of `%TypedArray%.prototype`, but for the two that sort.
//!
//! A conversion, a species constructor and a function of the program can each detach or shorten a buffer. So none of these
//! goes by a length across one: it asks for the view again, or reads element by element, where what is gone is `undefined`.
use super::{buffer_of, checked, create_with, detached_error, make, name_of, on_buffer, proto_of, size_of, this_array};
use crate::array::{self, callback, relative, relative_end};
use crate::buffer::species_constructor;
use crate::string::text::work;
use crate::{element, Out};
use sg_vm::typed::slots::{BYTES, LENGTH, OFFSET};
use sg_vm::{Args, Attrs, Class, Halt, Local, Scope, Store, View};

/// `ValidateTypedArray(this)`, for the methods whose error does not say which of them it is.
fn valid<'s, S: Store>(cx: &Scope<'_, S>, args: &Args<'s>, method: &str) -> Result<(Local<'s>, View), Halt> {
    let this = args.this();
    if !cx.is_object(this) || cx.class(this).element_size().is_none() {
        return Err(cx.type_error("this is not a typed array."));
    }
    view_of(cx, this, method)
}

/// As [`valid`], for the methods whose error names them.
pub(super) fn valid_named<'s, S: Store>(cx: &Scope<'_, S>, args: &Args<'s>, method: &str) -> Result<(Local<'s>, View), Halt> {
    view_of(cx, this_array(cx, args, method)?, method)
}

fn view_of<'s, S: Store>(cx: &Scope<'_, S>, array: Local<'s>, method: &str) -> Result<(Local<'s>, View), Halt> {
    cx.view(array).map(|view| (array, view)).ok_or_else(|| detached_error(cx, method))
}

/// `TypedArraySpeciesCreate` with a length.
fn create_like<'s, S: Store>(cx: &'s Scope<'_, S>, array: Local, length: u64, method: &str) -> Out<'s> {
    match species_constructor(cx, array)? {
        Some(constructor) => create_with(cx, constructor, length, method),
        None => make(cx, cx.class(array), length),
    }
}

/// Where element `i` of a view of `array` is, for [`Scope::copy_bytes`].
fn place_of<'s, S: Store>(cx: &'s Scope<'_, S>, array: Local, view: View, i: u64) -> Result<(Local<'s>, u64), Halt> {
    Ok((cx.slot(array, BYTES)?, view.offset + i * u64::from(size_of(cx.class(array)))))
}

fn copy<S: Store>(cx: &Scope<'_, S>, from: (Local, u64), to: (Local, u64), count: u64) -> Result<(), Halt> {
    cx.charge(work(count as usize))?;
    // Where nothing is left to copy, the two places can be behind the end.
    if count == 0 || cx.copy_bytes(from, to, count) {
        Ok(())
    } else {
        Err(Halt::Unsupported("a copy of a typed array that does not fit"))
    }
}

// ---- a function for each element ----

#[derive(Clone, Copy, PartialEq)]
enum Each {
    Visit,
    Every,
    Some,
    Map,
    Filter,
}

fn each<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, what: Each, method: &str) -> Out<'s> {
    let (this, view) = valid(cx, args, method)?;
    let f = callback(cx, args)?;
    let out = match what {
        Each::Map => create_like(cx, this, view.length, method)?,
        Each::Filter => cx.array()?,
        _ => cx.undefined(),
    };
    let mut taken = 0;
    for k in 0..view.length {
        let scope = cx.child();
        scope.charge(1)?;
        let key = element(&scope, k)?;
        let value = scope.get(this, key)?;
        let answer = scope.call(f, args.get(1), &[value, scope.number(k as f64), this])?;
        match what {
            Each::Visit => {}
            Each::Every if !scope.to_boolean(answer) => return Ok(cx.boolean(false)),
            Each::Some if scope.to_boolean(answer) => return Ok(cx.boolean(true)),
            Each::Every | Each::Some => {}
            Each::Map => {
                scope.set_as(out, key, answer, out)?;
            }
            Each::Filter if scope.to_boolean(answer) => {
                scope.define(out, element(&scope, taken)?, value, Attrs::DATA)?;
                taken += 1;
            }
            Each::Filter => {}
        }
    }
    match what {
        Each::Visit => Ok(cx.undefined()),
        Each::Every => Ok(cx.boolean(true)),
        Each::Some => Ok(cx.boolean(false)),
        Each::Map => Ok(out),
        Each::Filter => {
            let array = create_like(cx, this, taken, method)?;
            for k in 0..taken {
                let scope = cx.child();
                scope.charge(1)?;
                let key = element(&scope, k)?;
                scope.set_as(array, key, scope.get(out, key)?, array)?;
            }
            Ok(array)
        }
    }
}

pub(super) fn every<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    each(cx, &args, Each::Every, "%TypedArray%.prototype.every")
}

pub(super) fn filter<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    each(cx, &args, Each::Filter, "%TypedArray%.prototype.filter")
}

pub(super) fn for_each<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    each(cx, &args, Each::Visit, "%TypedArray%.prototype.forEach")
}

pub(super) fn map<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    each(cx, &args, Each::Map, "%TypedArray%.prototype.map")
}

pub(super) fn some<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    each(cx, &args, Each::Some, "%TypedArray%.prototype.some")
}

pub(super) fn find<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (this, view) = valid(cx, &args, "%TypedArray%.prototype.find")?;
    array::find_in(cx, &args, this, view.length, false, false)
}

pub(super) fn find_index<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (this, view) = valid(cx, &args, "%TypedArray%.prototype.findIndex")?;
    array::find_in(cx, &args, this, view.length, false, true)
}

pub(super) fn find_last<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (this, view) = valid(cx, &args, "%TypedArray%.prototype.findLast")?;
    array::find_in(cx, &args, this, view.length, true, false)
}

pub(super) fn find_last_index<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    // Chrome's error has the name in this order.
    let (this, view) = valid(cx, &args, "%TypedArray%.prototype.findIndexLast")?;
    array::find_in(cx, &args, this, view.length, true, true)
}

fn reduce_via<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, (this, view): (Local<'s>, View), backwards: bool) -> Out<'s> {
    let f = callback(cx, args)?;
    let result = cx.string("")?;
    let first = if args.len() > 1 {
        cx.assign(result, args.get(1));
        0
    } else if view.length > 0 {
        cx.assign(result, cx.get(this, element(cx, if backwards { view.length - 1 } else { 0 })?)?);
        1
    } else {
        return Err(cx.type_error("Reduce of empty array with no initial value"));
    };
    for i in first..view.length {
        let k = if backwards { view.length - 1 - i } else { i };
        let scope = cx.child();
        scope.charge(1)?;
        let value = scope.get(this, element(&scope, k)?)?;
        let answer = scope.call(f, scope.undefined(), &[result, value, scope.number(k as f64), this])?;
        scope.assign(result, answer);
    }
    Ok(result)
}

pub(super) fn reduce<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = args.this();
    if cx.is_object(this) && cx.class(this).element_size().is_some() && cx.view(this).is_none() {
        return Err(cx.type_error("Cannot perform %TypedArray%.prototype.reduce on a detached ArrayBuffer"));
    }
    reduce_via(cx, &args, valid(cx, &args, "%TypedArray%.prototype.reduce")?, false)
}

pub(super) fn reduce_right<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    reduce_via(cx, &args, valid(cx, &args, "%TypedArray%.prototype.reduceRight")?, true)
}

// ---- what looks for an element, and what makes a text ----

pub(super) fn includes<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (this, view) = valid(cx, &args, "%TypedArray%.prototype.includes")?;
    array::includes_in(cx, &args, this, view.length)
}

pub(super) fn index_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (this, view) = valid(cx, &args, "%TypedArray%.prototype.indexOf")?;
    array::index_of_in(cx, &args, this, view.length)
}

pub(super) fn last_index_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (this, view) = valid(cx, &args, "%TypedArray%.prototype.lastIndexOf")?;
    array::last_index_of_in(cx, &args, this, view.length)
}

pub(super) fn join<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (this, view) = valid_named(cx, &args, "%TypedArray%.prototype.join")?;
    let sep = if cx.is_undefined(args.get(0)) {
        vec![u16::from(b',')]
    } else {
        cx.to_units(args.get(0))?
    };
    if view.length > 0 {
        let min_len = (view.length - 1)
            .checked_mul(sep.len() as u64)
            .and_then(|s| s.checked_add(view.length));
        if !sg_vm::string_fits(min_len.and_then(|n| usize::try_from(n).ok())) {
            return Err(cx.range_error("Invalid string length"));
        }
    }
    array::join_with_sep(cx, this, view.length, &sep)
}

pub(super) fn to_locale_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (this, view) = valid_named(cx, &args, "%TypedArray%.prototype.toLocaleString")?;
    array::to_locale_string_in(cx, &args, this, view.length)
}

// ---- what changes the array ----

/// The view after the arguments of `fill` or `copyWithin` were converted. These two tell the two reasons apart.
fn still_there<S: Store>(cx: &Scope<'_, S>, array: Local, method: &str) -> Result<View, Halt> {
    if let Some(view) = cx.view(array) {
        return Ok(view);
    }
    let detached = cx.bytes_info(cx.slot(array, BYTES)?).detached;
    let why = if detached { "on a detached ArrayBuffer" } else { "out-of-bounds of the ArrayBuffer" };
    Err(cx.type_error(&format!("Cannot perform {method} {why}")))
}

pub(super) fn fill<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    const NAME: &str = "%TypedArray%.prototype.fill";
    let (this, view) = valid(cx, &args, NAME)?;
    let bigint = cx.class(this).is_bigint_typed();
    let (bits, num) = if bigint { (cx.to_bigint_bits(args.get(0))?, 0.0) } else { (0, cx.to_number(args.get(0))?) };
    let first = relative(cx, args.get(1), view.length)?;
    let end = relative_end(cx, args.get(2), view.length)?;
    let view = still_there(cx, this, NAME)?;
    let count = end.min(view.length).saturating_sub(first);
    if count == 0 {
        return Ok(this);
    }
    // The first one, and then a copy of all there are so far, over and over.
    if bigint {
        cx.put_bigint_bits(this, first as u32, bits);
    } else {
        cx.put_number(this, first as u32, num);
    }
    let mut done = 1;
    while done < count {
        let each = cx.child();
        let more = done.min(count - done);
        copy(&each, place_of(&each, this, view, first)?, place_of(&each, this, view, first + done)?, more * u64::from(size_of(cx.class(this))))?;
        done += more;
    }
    Ok(this)
}

pub(super) fn copy_within<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    const NAME: &str = "%TypedArray%.prototype.copyWithin";
    let (this, view) = valid(cx, &args, NAME)?;
    let to = relative(cx, args.get(0), view.length)?;
    let from = relative(cx, args.get(1), view.length)?;
    let end = relative_end(cx, args.get(2), view.length)?;
    let count = end.saturating_sub(from).min(view.length - to);
    if count > 0 {
        let view = still_there(cx, this, NAME)?;
        let count = count.min(view.length.saturating_sub(from.max(to)));
        copy(cx, place_of(cx, this, view, from)?, place_of(cx, this, view, to)?, count * u64::from(size_of(cx.class(this))))?;
    }
    Ok(this)
}

pub(super) fn reverse<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (this, view) = valid(cx, &args, "%TypedArray%.prototype.reverse")?;
    let bigint = cx.class(this).is_bigint_typed();
    for lower in 0..view.length / 2 {
        cx.charge(1)?;
        let (lower, upper) = (lower as u32, (view.length - 1 - lower) as u32);
        if bigint {
            if let (Some(a), Some(b)) = (cx.bigint_bits_at(this, lower), cx.bigint_bits_at(this, upper)) {
                cx.put_bigint_bits(this, lower, b);
                cx.put_bigint_bits(this, upper, a);
            }
        } else if let (Some(a), Some(b)) = (cx.number_at(this, lower), cx.number_at(this, upper)) {
            cx.put_number(this, lower, b);
            cx.put_number(this, upper, a);
        }
    }
    Ok(this)
}

pub(super) fn set<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    const NAME: &str = "%TypedArray%.prototype.set";
    let this = args.this();
    if !cx.is_object(this) || cx.class(this).element_size().is_none() {
        return Err(cx.type_error("this is not a typed array."));
    }
    let outside = || cx.range_error("offset is out of bounds");
    let offset = cx.to_integer(args.get(1))?;
    if offset < 0.0 {
        return Err(outside());
    }
    let (_, view) = view_of(cx, this, NAME)?;
    let source = args.get(0);
    if cx.is_object(source) && cx.class(source).element_size().is_some() {
        let (_, from) = view_of(cx, source, NAME)?;
        if cx.class(source).is_bigint_typed() != cx.class(this).is_bigint_typed() {
            return Err(cx.type_error("Cannot mix BigInt and other types, use explicit conversions"));
        }
        if offset + from.length as f64 > view.length as f64 {
            return Err(outside());
        }
        set_from_typed(cx, (source, from), (this, view), offset as u64)?;
        return Ok(cx.undefined());
    }
    let source = cx.to_object(source)?;
    let length = crate::length_of(cx, source)?;
    // The array's length is the one before the source was asked for its own.
    if offset + length as f64 > view.length as f64 {
        return Err(outside());
    }
    for i in 0..length {
        let scope = cx.child();
        scope.charge(1)?;
        let value = scope.get(source, element(&scope, i)?)?;
        scope.put_typed_element(this, (offset as u64 + i) as u32, value)?;
    }
    Ok(cx.undefined())
}

/// Whether the bytes of an element of `from` are those that `to` has for its number.
fn same_bytes(from: Class, to: Class) -> bool {
    use Class::{Float16Array, Float32Array, Float64Array, Int8Array, Uint8ClampedArray};
    let float = |class| matches!(class, Float16Array | Float32Array | Float64Array);
    from == to
        || (from.is_bigint_typed() == to.is_bigint_typed()
            && from.element_size() == to.element_size()
            && !float(from)
            && !float(to)
            && (from, to) != (Int8Array, Uint8ClampedArray))
}

/// Nothing of the program runs here, and the source fits.
fn set_from_typed<S: Store>(cx: &Scope<'_, S>, (source, from): (Local, View), (array, view): (Local, View), offset: u64) -> Result<(), Halt> {
    let bytes = from.length * u64::from(size_of(cx.class(source)));
    if same_bytes(cx.class(source), cx.class(array)) {
        return copy(cx, place_of(cx, source, from, 0)?, place_of(cx, array, view, offset)?, bytes);
    }
    let source = if cx.same(cx.slot(source, BYTES)?, cx.slot(array, BYTES)?) {
        // What is written could lie where it is still to be read.
        let apart = make(cx, cx.class(source), from.length)?;
        copy(cx, place_of(cx, source, from, 0)?, (cx.slot(apart, BYTES)?, 0), bytes)?;
        apart
    } else {
        source
    };
    for i in 0..from.length {
        cx.charge(1)?;
        if let Some(d) = cx.number_at(source, i as u32) {
            cx.put_number(array, (offset + i) as u32, d);
        }
    }
    Ok(())
}

// ---- what makes a new one ----

pub(super) fn slice<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    const NAME: &str = "%TypedArray%.prototype.slice";
    let (this, view) = valid_named(cx, &args, NAME)?;
    let first = relative(cx, args.get(0), view.length)?;
    let end = relative_end(cx, args.get(1), view.length)?;
    let count = end.saturating_sub(first);
    let new = create_like(cx, this, count, NAME)?;
    if count == 0 {
        return Ok(new);
    }
    let (_, view) = view_of(cx, this, NAME)?;
    let count = end.min(view.length).saturating_sub(first);
    if cx.class(new) != cx.class(this) {
        if cx.class(new).is_bigint_typed() != cx.class(this).is_bigint_typed() {
            return Err(cx.type_error("Cannot mix BigInt and other types, use explicit conversions"));
        }
        let bigint = cx.class(this).is_bigint_typed();
        for i in 0..count {
            cx.charge(1)?;
            if bigint {
                if let Some(bits) = cx.bigint_bits_at(this, (first + i) as u32) {
                    cx.put_bigint_bits(new, i as u32, bits);
                }
            } else if let Some(d) = cx.number_at(this, (first + i) as u32) {
                cx.put_number(new, i as u32, d);
            }
        }
        return Ok(new);
    }
    let Some(new_view) = cx.view(new) else { return Err(detached_error(cx, NAME)) };
    let (from, to) = (place_of(cx, this, view, first)?, place_of(cx, new, new_view, 0)?);
    let bytes = count * u64::from(size_of(cx.class(this)));
    // Byte after byte from the first on. If the new array starts inside what is copied, so do the bytes copied before:
    // no piece may be longer than the way between the two.
    let piece = if cx.same(from.0, to.0) && from.1 < to.1 { to.1 - from.1 } else { bytes };
    let mut done = 0;
    while done < bytes {
        let more = piece.min(bytes - done);
        copy(cx, (from.0, from.1 + done), (to.0, to.1 + done), more)?;
        done += more;
    }
    Ok(new)
}

pub(super) fn subarray<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    const NAME: &str = "%TypedArray%.prototype.subarray";
    let this = this_array(cx, &args, NAME)?;
    let class = cx.class(this);
    let buffer = buffer_of(cx, this)?;
    let length = cx.view(this).map_or(0, |view| view.length);
    let first = relative(cx, args.get(0), length)?;
    let follows = cx.is_undefined(cx.slot(this, LENGTH)?) && cx.is_undefined(args.get(1));
    let count = if follows { cx.undefined() } else { cx.number(relative_end(cx, args.get(1), length)?.saturating_sub(first) as f64) };
    // Both are far below 2^53.
    let offset = cx.number(cx.to_number(cx.slot(this, OFFSET)?)? + (first * u64::from(size_of(class))) as f64);
    if let Some(constructor) = species_constructor(cx, this)? {
        let given = [buffer, offset, count];
        let new = cx.construct(constructor, if follows { &given[..2] } else { &given })?;
        checked(cx, new, NAME)?;
        return Ok(new);
    }
    let new = cx.object_with(proto_of(cx, class), class, 4)?;
    on_buffer(cx, new, name_of(class), buffer, offset, count)?;
    Ok(new)
}

pub(super) fn to_reversed<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (this, view) = valid_named(cx, &args, "%TypedArray%.prototype.toReversed")?;
    let bigint = cx.class(this).is_bigint_typed();
    let new = make(cx, cx.class(this), view.length)?;
    for i in 0..view.length {
        cx.charge(1)?;
        let src = (view.length - 1 - i) as u32;
        if bigint {
            if let Some(bits) = cx.bigint_bits_at(this, src) {
                cx.put_bigint_bits(new, i as u32, bits);
            }
        } else if let Some(d) = cx.number_at(this, src) {
            cx.put_number(new, i as u32, d);
        }
    }
    Ok(new)
}

pub(super) fn with<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (this, view) = valid(cx, &args, "%TypedArray%.prototype.with")?;
    let bigint = cx.class(this).is_bigint_typed();
    let n = cx.to_integer(args.get(0))?;
    let index = if n < 0.0 { view.length as f64 + n } else { n };
    let (bits, value) = if bigint { (cx.to_bigint_bits(args.get(1))?, 0.0) } else { (0, cx.to_number(args.get(1))?) };
    // The index is one of the array as it is now, but the new one is as long as it was.
    if !(0.0..cx.view(this).map_or(0, |view| view.length) as f64).contains(&index) {
        return Err(cx.range_error("Invalid typed array index"));
    }
    let new = make(cx, cx.class(this), view.length)?;
    for i in 0..view.length {
        cx.charge(1)?;
        if bigint {
            let b = if i as f64 == index { bits } else { cx.bigint_bits_at(this, i as u32).unwrap_or(0) };
            cx.put_bigint_bits(new, i as u32, b);
        } else {
            // What is gone is `undefined`, which is NaN as a number.
            let d = if i as f64 == index { value } else { cx.number_at(this, i as u32).unwrap_or(f64::NAN) };
            cx.put_number(new, i as u32, d);
        }
    }
    Ok(new)
}
