//! `sort` and `toSorted`: what is sorted and where it goes. The order itself is `crate::sort`'s.
use super::{array_of_length, copy, delete_at, get_at, has_at, set_at};
use crate::message::complain;
use crate::{length_of, Out};
use sg_vm::{Args, Attrs, Halt, Key, Local, Scope, Store};

/// `SortCompare` for two values that are not `undefined`: whether `x` sorts before `y`, which is all the sort asks.
/// `sort` keeps the `undefined` ones out of what it compares and puts them last itself.
fn before<S: Store>(cx: &Scope<'_, S>, compare: Local, x: Local, y: Local) -> Result<bool, Halt> {
    if cx.is_undefined(compare) {
        let (x, y) = (cx.to_units(x)?, cx.to_units(y)?);
        return Ok(x < y);
    }
    let answer = cx.call(compare, cx.undefined(), &[x, y])?;
    // An answer that is not a number counts as "the same".
    Ok(cx.to_number(answer)? < 0.0)
}

/// The comparison function of `sort` and `toSorted`, asked for before anything else is.
fn comparison<'s, S: Store>(cx: &Scope<'_, S>, args: &Args<'s>) -> Result<Local<'s>, Halt> {
    let compare = args.get(0);
    if cx.is_undefined(compare) || cx.is_callable(compare) {
        Ok(compare)
    } else {
        Err(complain(cx, "The comparison function must be either a function or undefined: ", compare, ""))
    }
}

/// The elements of an array-like in order: those of `list` as `order` has them, and then so many `undefined`.
struct Sorted<'s> {
    list: Local<'s>,
    order: Vec<u32>,
    undefineds: u64,
}

/// `SortIndexedProperties`: for `sort`, which leaves holes out, or for `toSorted`, which reads them as any element.
fn sorted<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    o: Local,
    length: u64,
    compare: Local,
    in_place: bool,
) -> Result<Sorted<'s>, Halt> {
    // A list of their own: the comparator may change the array.
    let list = cx.array()?;
    let mut present: u32 = 0;
    let mut undefineds: u64 = 0;
    for k in 0..length {
        let scope = cx.child();
        scope.charge(1)?;
        if in_place && !has_at(&scope, o, k)? {
            continue;
        }
        let value = get_at(&scope, o, k)?;
        if scope.is_undefined(value) {
            undefineds += 1;
        } else {
            if present == u32::MAX - 1 {
                return Err(Halt::Unsupported("sorting an array this long"));
            }
            scope.define(list, Key::Index(present), value, Attrs::DATA)?;
            present += 1;
        }
    }
    // The positions in `list` are what is sorted, in the order V8 compares: each comparison roots only its two values.
    let mut order: Vec<u32> = (0..present).collect();
    let mut ask = |x, y| {
        let scope = cx.child();
        scope.charge(1)?;
        let (x, y) = (scope.get(list, Key::Index(x))?, scope.get(list, Key::Index(y))?);
        before(&scope, compare, x, y)
    };
    if in_place {
        crate::sort::sort(&mut order, &mut ask)?;
    } else {
        crate::sort::sort_by_runs(&mut order, &mut ask)?;
    }
    Ok(Sorted { list, order, undefineds })
}

pub(super) fn sort<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let compare = comparison(cx, &args)?;
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    if length < 2 {
        // V8 leaves these alone: an only element is neither read nor written.
        return Ok(o);
    }
    let Sorted { list, order, undefineds } = sorted(cx, o, length, compare, true)?;
    let mut k: u64 = 0;
    for position in order {
        let scope = cx.child();
        scope.charge(1)?;
        let value = scope.get(list, Key::Index(position))?;
        set_at(&scope, o, k, value)?;
        k += 1;
    }
    for _ in 0..undefineds {
        cx.charge(1)?;
        set_at(cx, o, k, cx.undefined())?;
        k += 1;
    }
    while k < length {
        cx.charge(1)?;
        // Only what was there is deleted: the holes moved to the end.
        if has_at(cx, o, k)? {
            delete_at(cx, o, k)?;
        }
        k += 1;
    }
    Ok(o)
}

pub(super) fn to_sorted<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let compare = comparison(cx, &args)?;
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    let out = array_of_length(cx, length)?;
    let Sorted { list, order, .. } = sorted(cx, o, length, compare, false)?;
    copy(cx, out, 0, length, |scope, k| match order.get(k as usize) {
        Some(position) => scope.get(list, Key::Index(*position)),
        None => Ok(scope.undefined()),
    })?;
    Ok(out)
}
