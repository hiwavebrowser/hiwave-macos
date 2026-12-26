//! `sort` and `toSorted`: what is sorted and where it goes. The order itself is `crate::sort`'s.
use super::{copy, delete_at, find_at, get_at, set_at, Answer};
use crate::message::complain;
use crate::{element, length_of, Out};
use sg_vm::{Args, Attrs, Halt, Key, Kind, Local, Scope, Store};

/// What the values of a list are compared by without a comparison function, where no code of the program has a say in
/// it and it is the same every time: a string's own text, which stays where it is (`None`), and the text of a number,
/// a boolean or `null`, made here once. `None` for the whole list when it has any other value.
fn texts<S: Store>(cx: &Scope<'_, S>, list: Local, length: u32) -> Result<Option<Vec<Option<Vec<u16>>>>, Halt> {
    let mut texts = Vec::new();
    for i in 0..length {
        let scope = cx.child();
        scope.charge(1)?;
        let value = get_at(&scope, list, i.into())?;
        texts.push(match scope.kind(value) {
            Kind::String => None,
            Kind::Int32 | Kind::Double | Kind::Bool | Kind::Null => Some(scope.to_units(value)?),
            _ => return Ok(None),
        });
    }
    Ok(Some(texts))
}

/// Lends the text [`texts`] has for the string or number `value`.
fn lend<S: Store, R>(cx: &Scope<'_, S>, text: &Option<Vec<u16>>, value: Local, f: impl FnOnce(&[u16]) -> R) -> R {
    match text {
        Some(text) => f(text),
        None => cx.store().with_string(cx.peek(value), f),
    }
}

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
pub(crate) fn comparison<'s, S: Store>(cx: &Scope<'_, S>, args: &Args<'s>) -> Result<Local<'s>, Halt> {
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
        let value = if in_place {
            let Some(value) = find_at(&scope, o, k)? else { continue };
            value
        } else {
            get_at(&scope, o, k)?
        };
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
    let texts = if cx.is_undefined(compare) { texts(cx, list, present)? } else { None };
    // The positions in `list` are what is sorted, in the order V8 compares: each comparison roots only its two values.
    let mut order: Vec<u32> = (0..present).collect();
    let mut ask = |x: u32, y: u32| {
        let scope = cx.child();
        scope.charge(1)?;
        let (a, b) = (get_at(&scope, list, x.into())?, get_at(&scope, list, y.into())?);
        match &texts {
            Some(texts) => Ok(lend(&scope, &texts[x as usize], a, |a| lend(&scope, &texts[y as usize], b, |b| a < b))),
            None => before(&scope, compare, a, b),
        }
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
        let value = get_at(&scope, list, position.into())?;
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
        if cx.has(o, element(cx, k)?)? {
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
    let out = Answer::plain(cx, length)?;
    let Sorted { list, order, .. } = sorted(cx, o, length, compare, false)?;
    copy(cx, out, 0, length, |scope, k| match order.get(k as usize) {
        Some(&position) => get_at(scope, list, position.into()),
        None => Ok(scope.undefined()),
    })?;
    Ok(out.object)
}
