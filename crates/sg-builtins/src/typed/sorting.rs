//! `sort` and `toSorted` of typed arrays.
//!
//! A program can see which elements are compared, and in what order. With a function that is no order, such as
//! `(x, y) => x > y`, the result depends on it too. This order is written from what Chrome was seen to do: a merge sort that
//! halves the array, sorts the first half, then the second, and compares the first element left of each.
use super::methods::valid_named;
use super::{place, proto_of, size_of};
use crate::array::comparison;
use crate::string::text::work;
use crate::Out;
use sg_vm::typed::slots::BYTES;
use sg_vm::{Args, Class, Halt, Kind, Local, Scope, Store, View};

/// A copy of the elements of `array`, as an array of the same kind. Its bytes count against the store's limits.
fn copy_of<'s, S: Store>(cx: &'s Scope<'_, S>, array: Local, view: View) -> Out<'s> {
    let bytes = view.length * u64::from(size_of(cx.class(array)));
    let copy = cx.object_with(proto_of(cx, cx.class(array)), cx.class(array), 4)?;
    let Some(new) = cx.new_bytes(bytes, None)? else { return Err(Halt::Unsupported("no memory to sort so long a typed array")) };
    cx.charge(work(bytes as usize))?;
    place(cx, copy, new, cx.undefined(), 0, cx.number(view.length as f64));
    if !cx.copy_bytes((cx.slot(array, BYTES)?, view.offset), (new, 0), bytes) {
        return Err(Halt::Unsupported("a copy of a typed array that does not fit"));
    }
    Ok(copy)
}

/// Whether `y` goes before `x` where there is no function to say so: -0 is before 0, and NaN is last.
fn goes_first(x: f64, y: f64) -> bool {
    y < x || (x.is_nan() && !y.is_nan()) || (x == 0.0 && y == 0.0 && y.is_sign_negative() && !x.is_sign_negative())
}

/// Sorts elements `from..to` of `into`. `spare` has the same elements there, and is left in any order.
fn sort_part<S: Store>(cx: &Scope<'_, S>, compare: Local, spare: Local, into: Local, (from, to): (u32, u32)) -> Result<(), Halt> {
    if to - from < 2 {
        return Ok(());
    }
    let middle = from + (to - from) / 2;
    sort_part(cx, compare, into, spare, (from, middle))?;
    sort_part(cx, compare, into, spare, (middle, to))?;
    let class = cx.class(into);
    let (mut left, mut right) = (from, middle);
    if class.is_bigint_typed() {
        let signed = class == Class::BigInt64Array;
        let at = |i: u32| cx.bigint_bits_at(spare, i).unwrap_or(0);
        for i in from..to {
            cx.charge(1)?;
            let take_right = if left == middle || right == to {
                left == middle
            } else if cx.is_undefined(compare) {
                let (x, y) = (at(left), at(right));
                if signed { (y as i64) < (x as i64) } else { y < x }
            } else {
                let scope = cx.child();
                let a = scope.bits_to_bigint(class, at(left))?;
                let b = scope.bits_to_bigint(class, at(right))?;
                let answer = scope.call(compare, scope.undefined(), &[a, b])?;
                if scope.kind(answer) == Kind::BigInt {
                    scope.with_bigint(answer, |x, _| !x.is_negative() && !x.limbs().is_empty())
                } else {
                    scope.to_number(answer)? > 0.0
                }
            };
            let next = if take_right { &mut right } else { &mut left };
            cx.put_bigint_bits(into, i, at(*next));
            *next += 1;
        }
        return Ok(());
    }
    // Nothing else has these two arrays: every element is there.
    let at = |i: u32| cx.number_at(spare, i).unwrap_or(f64::NAN);
    for i in from..to {
        cx.charge(1)?;
        let take_right = if left == middle || right == to {
            left == middle
        } else if cx.is_undefined(compare) {
            goes_first(at(left), at(right))
        } else {
            let scope = cx.child();
            let answer = scope.call(compare, scope.undefined(), &[scope.number(at(left)), scope.number(at(right))])?;
            // Also not where the answer is NaN.
            scope.to_number(answer)? > 0.0
        };
        let next = if take_right { &mut right } else { &mut left };
        cx.put_number(into, i, at(*next));
        *next += 1;
    }
    Ok(())
}

/// The elements of `array` in order, in a new array of the same kind.
fn sorted<'s, S: Store>(cx: &'s Scope<'_, S>, array: Local, view: View, compare: Local) -> Out<'s> {
    let sorted = copy_of(cx, array, view)?;
    if view.length > 1 {
        let scope = cx.child();
        let spare = copy_of(&scope, array, view)?;
        sort_part(&scope, compare, spare, sorted, (0, view.length as u32))?;
    }
    Ok(sorted)
}

pub(super) fn sort<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let compare = comparison(cx, &args)?;
    let (this, view) = valid_named(cx, &args, "%TypedArray%.prototype.sort")?;
    if view.length < 2 {
        return Ok(this);
    }
    let sorted = sorted(cx, this, view, compare)?;
    // The function may have made the array shorter: what fits is written.
    if let Some(now) = cx.view(this) {
        let bytes = now.length.min(view.length) * u64::from(size_of(cx.class(this)));
        cx.charge(work(bytes as usize))?;
        if !cx.copy_bytes((cx.slot(sorted, BYTES)?, 0), (cx.slot(this, BYTES)?, now.offset), bytes) {
            return Err(Halt::Unsupported("a copy of a typed array that does not fit"));
        }
    }
    Ok(this)
}

pub(super) fn to_sorted<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let compare = comparison(cx, &args)?;
    let (this, view) = valid_named(cx, &args, "%TypedArray%.prototype.toSorted")?;
    sorted(cx, this, view, compare)
}
