//! `Array` and `Array.prototype`.
//!
//! Every method here is the specification's generic algorithm: it reads and writes through the object's own
//! `[[Get]]`, `[[Set]]`, `[[HasProperty]]` and `[[Delete]]`, so it is right for any object and fast for none. What
//! they throw is worded as Chrome words it.
use crate::iterator::{not_iterable, Iteration};
use crate::message::{complain, complain_after, key_text, nearest_in, refuse, register, shown, wrong_value};
use crate::{built, constructor, create_from, element, kept, lacking, length_of, link, members, Out};
use sg_vm::{intrinsic, names, Args, Attrs, Class, ErrorKind, Halt, Key, Kind, Local, Scope, Store};

/// `2^53 - 1`: the longest an array-like may be.
const MAX_LENGTH: u64 = 9_007_199_254_740_991;

/// How many arrays inside one another `flat` goes into before it throws, which is what ends an array that holds itself.
/// It is this build's own limit: Chrome's depends on how deep the program is in calls, and is 8,824 at most.
const MAX_NESTING: usize = 10_000;

/// The methods a `with` statement does not take from an array, in V8's order.
const UNSCOPABLES: &[&str] = &[
    "at",
    "copyWithin",
    "entries",
    "fill",
    "find",
    "findIndex",
    "findLast",
    "findLastIndex",
    "flat",
    "flatMap",
    "includes",
    "keys",
    "toReversed",
    "toSorted",
    "toSpliced",
    "values",
];

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.at(intrinsic::ARRAY_PROTO);
    let statics =
        [built("isArray", 1, is_array::<S>), built("from", 1, from::<S>), lacking("fromAsync"), built("of", 0, of::<S>)];
    let array = constructor(&cx, "Array", 1, construct::<S>, proto, &statics)?;
    cx.keep(kept::ARRAY, array);
    let species = cx.function("get [Symbol.species]", 0, species::<S>)?;
    cx.define_accessor(array, Key::SPECIES, species, cx.undefined(), Attrs::CONFIGURABLE)?;
    link(&cx, proto, array)?;
    let on_prototype = [
        built("at", 1, at::<S>),
        built("concat", 1, concat::<S>),
        built("copyWithin", 2, copy_within::<S>),
        built("fill", 1, fill::<S>),
        built("find", 1, find::<S>),
        built("findIndex", 1, find_index::<S>),
        built("findLast", 1, find_last::<S>),
        built("findLastIndex", 1, find_last_index::<S>),
        built("lastIndexOf", 1, last_index_of::<S>),
        built("pop", 0, pop::<S>),
        built("push", 1, push::<S>),
        built("reverse", 0, reverse::<S>),
        built("shift", 0, shift::<S>),
        built("unshift", 1, unshift::<S>),
        built("slice", 2, slice::<S>),
        built("sort", 1, sort::<S>),
        built("splice", 2, splice::<S>),
        built("includes", 1, includes::<S>),
        built("indexOf", 1, index_of::<S>),
        built("join", 1, join::<S>),
    ];
    members(&cx, proto, &on_prototype)?;
    // `keys`, `entries` and `values` have their place here, and `values` is `Symbol.iterator` too.
    crate::iterator::install(&cx)?;
    let on_prototype = [
        built("forEach", 1, for_each::<S>),
        built("filter", 1, filter::<S>),
        built("flat", 0, flat::<S>),
        built("flatMap", 1, flat_map::<S>),
        built("map", 1, map::<S>),
        built("every", 1, every::<S>),
        built("some", 1, some::<S>),
        built("reduce", 1, reduce::<S>),
        built("reduceRight", 1, reduce_right::<S>),
        built("toReversed", 0, to_reversed::<S>),
        built("toSorted", 1, to_sorted::<S>),
        built("toSpliced", 2, to_spliced::<S>),
        built("with", 2, with::<S>),
        built("toLocaleString", 0, to_locale_string::<S>),
        built("toString", 0, to_string::<S>),
    ];
    members(&cx, proto, &on_prototype)?;
    let unscopables = cx.object_with(cx.null(), Class::Ordinary, 0)?;
    for name in UNSCOPABLES {
        cx.define(unscopables, cx.key(name)?, cx.boolean(true), Attrs::DATA)?;
    }
    cx.define(proto, Key::UNSCOPABLES, unscopables, Attrs::CONFIGURABLE)
}

// ---- the pieces every method is made of ----

fn get_at<'s, S: Store>(cx: &'s Scope<'_, S>, object: Local, index: u64) -> Out<'s> {
    cx.get(object, element(cx, index)?)
}

fn has_at<S: Store>(cx: &Scope<'_, S>, object: Local, index: u64) -> Result<bool, Halt> {
    cx.has(object, element(cx, index)?)
}

/// `Set(object, index, value, true)`.
fn set_at<S: Store>(cx: &Scope<'_, S>, object: Local, index: u64, value: Local) -> Result<(), Halt> {
    let scope = cx.child();
    set_key(&scope, object, element(&scope, index)?, value)
}

fn set_length<S: Store>(cx: &Scope<'_, S>, object: Local, length: u64) -> Result<(), Halt> {
    let scope = cx.child();
    set_key(&scope, object, names::LENGTH, scope.number(length as f64))
}

fn set_key<S: Store>(cx: &Scope<'_, S>, object: Local, key: Key, value: Local) -> Result<(), Halt> {
    if cx.set_as(object, key, value, object)? {
        Ok(())
    } else {
        Err(set_refused(cx, object, key).unwrap_or_else(|halt| halt))
    }
}

/// `DeletePropertyOrThrow`.
fn delete_at<S: Store>(cx: &Scope<'_, S>, object: Local, index: u64) -> Result<(), Halt> {
    let scope = cx.child();
    let key = element(&scope, index)?;
    if scope.delete(object, key)? {
        Ok(())
    } else {
        Err(complain_after(&scope, &around("Cannot delete property '", &key_text(&scope, key)?, "' of "), object, ""))
    }
}

/// `CreateDataPropertyOrThrow`.
fn create_at<S: Store>(cx: &Scope<'_, S>, object: Local, index: u64, value: Local) -> Result<(), Halt> {
    let scope = cx.child();
    let key = element(&scope, index)?;
    if scope.create(object, key, value)? {
        Ok(())
    } else {
        Err(create_refused(&scope, object, key).unwrap_or_else(|halt| halt))
    }
}

// ---- what V8 says of a change that was refused: found afterwards, from what the object is ----

fn around(before: &str, middle: &[u16], after: &str) -> Vec<u16> {
    before.encode_utf16().chain(middle.iter().copied()).chain(after.encode_utf16()).collect()
}

fn read_only<S: Store>(cx: &Scope<'_, S>, object: Local, key: Key) -> Result<Halt, Halt> {
    let before =
        around("Cannot assign to read only property '", &key_text(cx, key)?, &format!("' of {} '", cx.type_of(object)));
    Ok(complain_after(cx, &before, object, "'"))
}

/// The error for a `[[Set]]` that answered `false`. V8 names the object that has the getter, and otherwise the one
/// that was assigned to.
fn set_refused<S: Store>(cx: &Scope<'_, S>, object: Local, key: Key) -> Result<Halt, Halt> {
    let holder = register(cx, object)?;
    let found = nearest_in(cx, holder, key)?;
    match found {
        Some(attrs) if attrs.accessor() => Ok(complain_after(
            cx,
            &around("Cannot set property ", &key_text(cx, key)?, " of "),
            holder,
            " which has only a getter",
        )),
        Some(attrs) if !attrs.writable() => read_only(cx, object, key),
        // A `length` that may change was refused by an element that may not go, which is now the last.
        Some(_) if cx.is_array(object) && key == names::LENGTH => {
            let last = cx.array_length(object).saturating_sub(1);
            Ok(complain(
                cx,
                &format!("Failed to set the 'length' property on 'Array': Cannot delete property '{last}' of "),
                object,
                "",
            ))
        }
        _ if !cx.is_extensible(object) => Ok(refuse(
            cx,
            ErrorKind::Type,
            Some(&around("Cannot add property ", &key_text(cx, key)?, ", object is not extensible")),
        )),
        // An element past the end of an array whose length is fixed.
        _ => read_only(cx, object, names::LENGTH),
    }
}

/// The error for a `CreateDataProperty` that answered `false`.
fn create_refused<S: Store>(cx: &Scope<'_, S>, object: Local, key: Key) -> Result<Halt, Halt> {
    let text = if cx.has_own(object, key)? {
        around("Cannot redefine property: ", &key_text(cx, key)?, "")
    } else if !cx.is_extensible(object) {
        around("Cannot define property ", &key_text(cx, key)?, ", object is not extensible")
    } else {
        return read_only(cx, object, names::LENGTH);
    };
    Ok(refuse(cx, ErrorKind::Type, Some(&text)))
}

/// An index argument counted from the end when negative, kept within `0..=length`.
fn relative<S: Store>(cx: &Scope<'_, S>, value: Local, length: u64) -> Result<u64, Halt> {
    let n = cx.to_integer(value)?;
    Ok(if n < 0.0 { (length as f64 + n).max(0.0) as u64 } else { n.min(length as f64) as u64 })
}

/// As `relative`, for an argument that means `length` when it is `undefined`.
fn relative_end<S: Store>(cx: &Scope<'_, S>, value: Local, length: u64) -> Result<u64, Halt> {
    if cx.is_undefined(value) {
        Ok(length)
    } else {
        relative(cx, value, length)
    }
}

/// `ArrayCreate(length)`.
fn array_of_length<'s, S: Store>(cx: &'s Scope<'_, S>, length: u64) -> Out<'s> {
    if length > u64::from(u32::MAX) {
        return Err(cx.range_error("Invalid array length"));
    }
    let array = cx.array()?;
    if length > 0 {
        set_length(cx, array, length)?;
    }
    Ok(array)
}

/// `get Array[Symbol.species]`.
fn species<'s, S: Store>(_: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(args.this())
}

/// `ArraySpeciesCreate`.
fn species_create<'s, S: Store>(cx: &'s Scope<'_, S>, original: Local, length: u64) -> Out<'s> {
    if !cx.is_array(original) {
        return array_of_length(cx, length);
    }
    let mut c = cx.get(original, names::CONSTRUCTOR)?;
    if cx.is_object(c) {
        c = cx.get(c, Key::SPECIES)?;
        if cx.is_nullish(c) {
            return array_of_length(cx, length);
        }
    }
    if cx.is_undefined(c) {
        return array_of_length(cx, length);
    }
    if !cx.is_constructor(c) {
        return Err(cx.type_error("object.constructor[Symbol.species] is not a constructor"));
    }
    cx.construct(c, &[cx.number(length as f64)])
}

/// `ToObject(this)`, for the methods that name themselves when there is no object to be had.
fn this_object<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>) -> Out<'s> {
    if cx.is_nullish(args.this()) {
        let name = cx.native_name(args.callee()).unwrap_or_default();
        return Err(cx.type_error(&format!("Array.prototype.{name} called on null or undefined")));
    }
    cx.to_object(args.this())
}

fn callback<'s, S: Store>(cx: &Scope<'_, S>, args: &Args<'s>) -> Result<Local<'s>, Halt> {
    let f = args.get(0);
    if cx.is_callable(f) {
        Ok(f)
    } else {
        Err(wrong_value(cx, f, " is not a function"))
    }
}

/// `SameValueZero`.
fn same_value_zero<S: Store>(cx: &Scope<'_, S>, a: Local, b: Local) -> bool {
    cx.strict_equal(a, b) || (!cx.strict_equal(a, a) && !cx.strict_equal(b, b))
}

// ---- Array ----

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let array = create_from(cx, &args, intrinsic::ARRAY_PROTO, Class::Array, 0)?;
    if args.len() == 1 {
        let length = args.get(0);
        if matches!(cx.kind(length), Kind::Int32 | Kind::Double) {
            let n = cx.to_number(length)?;
            if n < 0.0 || n > f64::from(u32::MAX) || n.fract() != 0.0 || n.is_nan() {
                return Err(cx.range_error("Invalid array length"));
            }
            set_length(cx, array, n as u64)?;
            return Ok(array);
        }
    }
    for (i, item) in args.iter().enumerate() {
        cx.define(array, Key::Index(i as u32), item, Attrs::DATA)?;
    }
    Ok(array)
}

fn is_array<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.boolean(cx.is_array(args.get(0))))
}

fn from<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (c, items, map) = (args.this(), args.get(0), args.get(1));
    if !cx.is_undefined(map) && !cx.is_callable(map) {
        return Err(wrong_value(cx, map, " is not a function"));
    }
    if cx.is_nullish(items) {
        return Err(not_iterable(cx, items));
    }
    let method = cx.get(items, Key::ITERATOR)?;
    if !cx.is_nullish(method) {
        if !cx.is_callable(method) {
            return Err(cx.type_error(
                "%Array%.from requires that the property of the first argument, items[Symbol.iterator], when exists, be a function",
            ));
        }
        let out = if cx.is_constructor(c) { cx.construct(c, &[])? } else { cx.array()? };
        let iteration = Iteration::open_with(cx, items, method)?;
        let mut k = 0;
        loop {
            let each = cx.child();
            let Some(value) = iteration.step(&each)? else { break };
            from_one(&each, &args, out, k, value).map_err(|halt| iteration.close(&each, halt))?;
            k += 1;
        }
        set_length(cx, out, k)?;
        return Ok(out);
    }
    let o = cx.to_object(items)?;
    let length = length_of(cx, o)?;
    let out =
        if cx.is_constructor(c) { cx.construct(c, &[cx.number(length as f64)])? } else { array_of_length(cx, length)? };
    for k in 0..length {
        let each = cx.child();
        each.charge(1)?;
        let value = get_at(&each, o, k)?;
        from_one(&each, &args, out, k, value)?;
    }
    set_length(cx, out, length)?;
    Ok(out)
}

/// One element of `Array.from`: what the map function makes of `value`, when there is one, stored as element `k`.
fn from_one<S: Store>(cx: &Scope<'_, S>, args: &Args, out: Local, k: u64, value: Local) -> Result<(), Halt> {
    let map = args.get(1);
    if cx.is_undefined(map) {
        return create_at(cx, out, k, value);
    }
    let mapped = cx.call(map, args.get(2), &[value, cx.number(k as f64)])?;
    create_at(cx, out, k, mapped)
}

fn of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let length = args.len() as u64;
    let c = args.this();
    let array =
        if cx.is_constructor(c) { cx.construct(c, &[cx.number(length as f64)])? } else { array_of_length(cx, length)? };
    for (i, item) in args.iter().enumerate() {
        create_at(cx, array, i as u64, item)?;
    }
    set_length(cx, array, length)?;
    Ok(array)
}

// ---- Array.prototype ----

fn at<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    let n = cx.to_integer(args.get(0))?;
    let k = if n >= 0.0 { n } else { length as f64 + n };
    if k < 0.0 || k >= length as f64 {
        return Ok(cx.undefined());
    }
    get_at(cx, o, k as u64)
}

fn concat<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = this_object(cx, &args)?;
    let out = species_create(cx, o, 0)?;
    let mut n: u64 = 0;
    for i in 0..=args.len() {
        let item = if i == 0 { o } else { args.get(i - 1) };
        // `IsConcatSpreadable`: what the item says of itself, and an array when it says nothing.
        let spreads = cx.is_object(item) && {
            let says = cx.get(item, Key::IS_CONCAT_SPREADABLE)?;
            if cx.is_undefined(says) {
                cx.is_array(item)
            } else {
                cx.to_boolean(says)
            }
        };
        if spreads {
            let length = length_of(cx, item)?;
            if n + length > MAX_LENGTH {
                return Err(cx.type_error("Invalid array length"));
            }
            for k in 0..length {
                let each = cx.child();
                each.charge(1)?;
                if has_at(&each, item, k)? {
                    let v = get_at(&each, item, k)?;
                    create_at(&each, out, n, v)?;
                }
                n += 1;
            }
        } else {
            if n >= MAX_LENGTH {
                return Err(cx.type_error("Invalid array length"));
            }
            create_at(cx, out, n, item)?;
            n += 1;
        }
    }
    set_length(cx, out, n)?;
    Ok(out)
}

fn copy_within<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    let to = relative(cx, args.get(0), length)?;
    let from = relative(cx, args.get(1), length)?;
    let end = relative_end(cx, args.get(2), length)?;
    let count = end.saturating_sub(from).min(length - to);
    // From the last when the first ones would be written over before they are read.
    move_elements(cx, o, from, to, count, from < to && to < from + count)?;
    Ok(o)
}

/// What a method that calls a function on every element does with each answer.
#[derive(Clone, Copy, PartialEq)]
enum Each {
    /// `forEach`: the answers are dropped.
    Visit,
    Every,
    Some,
    Map,
    Filter,
}

fn each<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>, what: Each) -> Out<'s> {
    let o = this_object(cx, &args)?;
    let length = length_of(cx, o)?;
    let f = callback(cx, &args)?;
    let this = args.get(1);
    let out = match what {
        Each::Map => species_create(cx, o, length)?,
        Each::Filter => species_create(cx, o, 0)?,
        _ => cx.undefined(),
    };
    let mut kept_count = 0;
    for k in 0..length {
        let scope = cx.child();
        scope.charge(1)?;
        if !has_at(&scope, o, k)? {
            continue;
        }
        let value = get_at(&scope, o, k)?;
        let answer = scope.call(f, this, &[value, scope.number(k as f64), o])?;
        match what {
            Each::Visit => {}
            Each::Every => {
                if !scope.to_boolean(answer) {
                    return Ok(cx.boolean(false));
                }
            }
            Each::Some => {
                if scope.to_boolean(answer) {
                    return Ok(cx.boolean(true));
                }
            }
            Each::Map => create_at(&scope, out, k, answer)?,
            Each::Filter => {
                if scope.to_boolean(answer) {
                    create_at(&scope, out, kept_count, value)?;
                    kept_count += 1;
                }
            }
        }
    }
    Ok(match what {
        Each::Visit => cx.undefined(),
        Each::Every => cx.boolean(true),
        Each::Some => cx.boolean(false),
        Each::Map | Each::Filter => out,
    })
}

fn every<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    each(cx, args, Each::Every)
}

fn filter<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    each(cx, args, Each::Filter)
}

fn for_each<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    each(cx, args, Each::Visit)
}

fn map<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    each(cx, args, Each::Map)
}

fn some<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    each(cx, args, Each::Some)
}

fn fill<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    let from = relative(cx, args.get(1), length)?;
    let to = relative_end(cx, args.get(2), length)?;
    for k in from..to {
        cx.charge(1)?;
        set_at(cx, o, k, args.get(0))?;
    }
    Ok(o)
}

/// `FindViaPredicate`: the index and the value, or neither.
fn find_via<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, backwards: bool, index: bool) -> Out<'s> {
    let o = this_object(cx, args)?;
    let length = length_of(cx, o)?;
    let f = callback(cx, args)?;
    let found = cx.string("")?;
    for i in 0..length {
        let k = if backwards { length - 1 - i } else { i };
        let scope = cx.child();
        scope.charge(1)?;
        let value = get_at(&scope, o, k)?;
        let answer = scope.call(f, args.get(1), &[value, scope.number(k as f64), o])?;
        if scope.to_boolean(answer) {
            if index {
                return Ok(cx.number(k as f64));
            }
            scope.assign(found, value);
            return Ok(found);
        }
    }
    Ok(if index { cx.int(-1) } else { cx.undefined() })
}

fn find<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    find_via(cx, &args, false, false)
}

fn find_index<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    find_via(cx, &args, false, true)
}

fn find_last<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    find_via(cx, &args, true, false)
}

fn find_last_index<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    find_via(cx, &args, true, true)
}

fn flat<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    let depth = if cx.is_undefined(args.get(0)) { 1.0 } else { cx.to_integer(args.get(0))? };
    let out = species_create(cx, o, 0)?;
    flatten(cx, out, o, length, depth, None)?;
    Ok(out)
}

fn flat_map<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    let f = callback(cx, &args)?;
    let out = species_create(cx, o, 0)?;
    flatten(cx, out, o, length, 1.0, Some((f, args.get(1))))?;
    Ok(out)
}

/// `FlattenIntoArray`: the elements of `source` go to the end of `out`, and in place of one that is an array, up to
/// `depth` arrays down, its own do. `map` is the function `flatMap` calls on the elements of `source`, and its `this`.
fn flatten<S: Store>(
    cx: &Scope<'_, S>,
    out: Local,
    source: Local,
    length: u64,
    depth: f64,
    map: Option<(Local, Local)>,
) -> Result<(), Halt> {
    // The arrays being gone through, outermost first, and for each its next element and its length. The innermost is
    // in a register of its own too.
    let open = cx.array()?;
    cx.define(open, Key::Index(0), source, Attrs::DATA)?;
    let mut levels = vec![(0, length)];
    let current = register(cx, source)?;
    let mut n = 0;
    while let Some((next, length)) = levels.last_mut() {
        let scope = cx.child();
        scope.charge(1)?;
        if *next == *length {
            levels.pop();
            if let Some(outer) = levels.len().checked_sub(1) {
                scope.assign(current, scope.get(open, Key::Index(outer as u32))?);
            }
            continue;
        }
        let k = *next;
        *next += 1;
        if !has_at(&scope, current, k)? {
            continue;
        }
        let mut value = get_at(&scope, current, k)?;
        if let (Some((f, this)), 1) = (map, levels.len()) {
            value = scope.call(f, this, &[value, scope.number(k as f64), source])?;
        }
        if levels.len() as f64 <= depth && scope.is_array(value) {
            if levels.len() == MAX_NESTING {
                return Err(scope.range_error("Maximum call stack size exceeded"));
            }
            let inner = length_of(&scope, value)?;
            scope.define(open, Key::Index(levels.len() as u32), value, Attrs::DATA)?;
            scope.assign(current, value);
            levels.push((0, inner));
        } else {
            create_at(&scope, out, n, value)?;
            n += 1;
        }
    }
    Ok(())
}

fn includes<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    if length == 0 {
        return Ok(cx.boolean(false));
    }
    let from = relative(cx, args.get(1), length)?;
    for k in from..length {
        let scope = cx.child();
        scope.charge(1)?;
        let value = get_at(&scope, o, k)?;
        if same_value_zero(&scope, value, args.get(0)) {
            return Ok(cx.boolean(true));
        }
    }
    Ok(cx.boolean(false))
}

fn index_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = this_object(cx, &args)?;
    let length = length_of(cx, o)?;
    if length == 0 {
        return Ok(cx.int(-1));
    }
    let from = relative(cx, args.get(1), length)?;
    for k in from..length {
        let scope = cx.child();
        scope.charge(1)?;
        if has_at(&scope, o, k)? {
            let value = get_at(&scope, o, k)?;
            if scope.strict_equal(value, args.get(0)) {
                return Ok(cx.number(k as f64));
            }
        }
    }
    Ok(cx.int(-1))
}

fn last_index_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    if length == 0 {
        return Ok(cx.int(-1));
    }
    let n = if args.len() > 1 { cx.to_integer(args.get(1))? } else { length as f64 - 1.0 };
    let start = if n >= 0.0 { n.min(length as f64 - 1.0) } else { length as f64 + n };
    if start < 0.0 {
        return Ok(cx.int(-1));
    }
    let mut k = start as u64;
    loop {
        let scope = cx.child();
        scope.charge(1)?;
        if has_at(&scope, o, k)? {
            let value = get_at(&scope, o, k)?;
            if scope.strict_equal(value, args.get(0)) {
                return Ok(cx.number(k as f64));
            }
        }
        if k == 0 {
            return Ok(cx.int(-1));
        }
        k -= 1;
    }
}

fn join<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    let separator = if cx.is_undefined(args.get(0)) { vec![u16::from(b',')] } else { cx.to_units(args.get(0))? };
    joined(cx, o, length, &separator, &|scope, value| scope.to_units(value))
}

fn to_locale_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    let name = cx.key("toLocaleString")?;
    joined(cx, o, length, &[u16::from(b',')], &|scope, value| {
        let method = scope.get(value, name)?;
        if !scope.is_callable(method) {
            return Err(wrong_value(scope, method, " is not a function"));
        }
        // Both are passed on, given or not.
        scope.to_units(scope.call(method, value, &[args.get(0), args.get(1)])?)
    })
}

/// The text of one element that is neither `undefined` nor `null`.
type TextOf<'f, S> = &'f dyn Fn(&Scope<'_, S>, Local) -> Result<Vec<u16>, Halt>;

fn joined<'s, S: Store>(cx: &'s Scope<'_, S>, o: Local, length: u64, separator: &[u16], text_of: TextOf<'_, S>) -> Out<'s> {
    // An array that is being joined already joins as nothing where it meets itself, as in V8: a list of the ones in
    // hand says so.
    let joining = cx.at(kept::JOINING);
    let depth = cx.array_length(joining);
    if length == 0 {
        return cx.string("");
    }
    for i in 0..depth {
        let found = {
            let scope = cx.child();
            scope.same(scope.get(joining, Key::Index(i))?, o)
        };
        if found {
            return cx.string("");
        }
    }
    cx.define(joining, Key::Index(depth), o, Attrs::DATA)?;
    let text = join_all(cx, o, length, separator, text_of);
    cx.set(joining, names::LENGTH, cx.number(depth.into()))?;
    text
}

fn join_all<'s, S: Store>(
    cx: &'s Scope<'_, S>,
    o: Local,
    length: u64,
    separator: &[u16],
    text_of: TextOf<'_, S>,
) -> Out<'s> {
    let mut text: Vec<u16> = Vec::new();
    for k in 0..length {
        let scope = cx.child();
        scope.charge(1)?;
        if k > 0 {
            text.extend(separator);
        }
        let value = get_at(&scope, o, k)?;
        if !scope.is_nullish(value) {
            text.extend(text_of(&scope, value)?);
        }
        // The longest string there can be: past it the result could not be made.
        if text.len() > (1 << 29) {
            return Err(cx.range_error("Invalid string length"));
        }
    }
    cx.string_units(&text)
}

fn pop<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    if length == 0 {
        set_length(cx, o, 0)?;
        return Ok(cx.undefined());
    }
    let last = get_at(cx, o, length - 1)?;
    delete_at(cx, o, length - 1)?;
    set_length(cx, o, length - 1)?;
    Ok(last)
}

fn push<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let mut length = length_of(cx, o)?;
    if length + args.len() as u64 > MAX_LENGTH {
        let count = args.len();
        return Err(cx.type_error(&format!(
            "Pushing {count} elements on an array-like of length {length} is disallowed, as the total surpasses 2**53-1"
        )));
    }
    for item in args.iter() {
        set_at(cx, o, length, item)?;
        length += 1;
    }
    set_length(cx, o, length)?;
    Ok(cx.number(length as f64))
}

fn reduce_via<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, backwards: bool) -> Out<'s> {
    let o = this_object(cx, args)?;
    let length = length_of(cx, o)?;
    let f = callback(cx, args)?;
    let at = |i: u64| if backwards { length - 1 - i } else { i };
    let accumulator = cx.string("")?;
    let mut i = 0;
    if args.len() >= 2 {
        cx.assign(accumulator, args.get(1));
    } else {
        let mut found = false;
        while i < length && !found {
            let scope = cx.child();
            scope.charge(1)?;
            if has_at(&scope, o, at(i))? {
                let value = get_at(&scope, o, at(i))?;
                scope.assign(accumulator, value);
                found = true;
            }
            i += 1;
        }
        if !found {
            return Err(cx.type_error("Reduce of empty array with no initial value"));
        }
    }
    while i < length {
        let scope = cx.child();
        scope.charge(1)?;
        let k = at(i);
        if has_at(&scope, o, k)? {
            let value = get_at(&scope, o, k)?;
            let answer = scope.call(f, scope.undefined(), &[accumulator, value, scope.number(k as f64), o])?;
            scope.assign(accumulator, answer);
        }
        i += 1;
    }
    Ok(accumulator)
}

fn reduce<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    reduce_via(cx, &args, false)
}

fn reduce_right<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    reduce_via(cx, &args, true)
}

fn reverse<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    for lower in 0..length / 2 {
        let upper = length - 1 - lower;
        let scope = cx.child();
        scope.charge(1)?;
        let lower_there = has_at(&scope, o, lower)?;
        let lower_value = if lower_there { get_at(&scope, o, lower)? } else { scope.undefined() };
        let upper_there = has_at(&scope, o, upper)?;
        let upper_value = if upper_there { get_at(&scope, o, upper)? } else { scope.undefined() };
        match (lower_there, upper_there) {
            (true, true) => {
                set_at(&scope, o, lower, upper_value)?;
                set_at(&scope, o, upper, lower_value)?;
            }
            (false, true) => {
                set_at(&scope, o, lower, upper_value)?;
                delete_at(&scope, o, upper)?;
            }
            (true, false) => {
                delete_at(&scope, o, lower)?;
                set_at(&scope, o, upper, lower_value)?;
            }
            (false, false) => {}
        }
    }
    Ok(o)
}

/// Moves `count` elements from `from` on so that they start at `to`, the last first when `backwards`, keeping holes as
/// holes.
fn move_elements<S: Store>(
    cx: &Scope<'_, S>,
    o: Local,
    from: u64,
    to: u64,
    count: u64,
    backwards: bool,
) -> Result<(), Halt> {
    for i in 0..count {
        let i = if backwards { count - 1 - i } else { i };
        let scope = cx.child();
        scope.charge(1)?;
        if has_at(&scope, o, from + i)? {
            let value = get_at(&scope, o, from + i)?;
            set_at(&scope, o, to + i, value)?;
        } else {
            delete_at(&scope, o, to + i)?;
        }
    }
    Ok(())
}

fn shift<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    if length == 0 {
        set_length(cx, o, 0)?;
        return Ok(cx.undefined());
    }
    let first = get_at(cx, o, 0)?;
    move_elements(cx, o, 1, 0, length - 1, false)?;
    delete_at(cx, o, length - 1)?;
    set_length(cx, o, length - 1)?;
    Ok(first)
}

fn unshift<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    let count = args.len() as u64;
    if count > 0 {
        if length + count > MAX_LENGTH {
            return Err(cx.type_error("Invalid array length"));
        }
        move_elements(cx, o, 0, count, length, true)?;
        for (i, item) in args.iter().enumerate() {
            set_at(cx, o, i as u64, item)?;
        }
    }
    set_length(cx, o, length + count)?;
    Ok(cx.number((length + count) as f64))
}

fn slice<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    let from = relative(cx, args.get(0), length)?;
    let to = relative_end(cx, args.get(1), length)?;
    let out = species_create(cx, o, to.saturating_sub(from))?;
    let mut n = 0;
    for k in from..to {
        let scope = cx.child();
        scope.charge(1)?;
        if has_at(&scope, o, k)? {
            let value = get_at(&scope, o, k)?;
            create_at(&scope, out, n, value)?;
        }
        n += 1;
    }
    set_length(cx, out, n)?;
    Ok(out)
}

/// Where `splice` and `toSpliced` start, and how many elements they take out.
fn spliced<S: Store>(cx: &Scope<'_, S>, args: &Args, length: u64) -> Result<(u64, u64), Halt> {
    let start = relative(cx, args.get(0), length)?;
    let count = match args.len() {
        0 => 0,
        1 => length - start,
        _ => (cx.to_integer(args.get(1))?.max(0.0) as u64).min(length - start),
    };
    Ok((start, count))
}

fn splice<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    let (start, delete) = spliced(cx, &args, length)?;
    let items = args.len().saturating_sub(2) as u64;
    if length + items - delete > MAX_LENGTH {
        return Err(cx.type_error("Invalid array length"));
    }
    let removed = species_create(cx, o, delete)?;
    for k in 0..delete {
        let scope = cx.child();
        scope.charge(1)?;
        if has_at(&scope, o, start + k)? {
            let value = get_at(&scope, o, start + k)?;
            create_at(&scope, removed, k, value)?;
        }
    }
    set_length(cx, removed, delete)?;
    if items != delete {
        move_elements(cx, o, start + delete, start + items, length - start - delete, items > delete)?;
        // What the move left past the new end goes, last first.
        let mut k = length;
        while k > length + items - delete {
            cx.charge(1)?;
            delete_at(cx, o, k - 1)?;
            k -= 1;
        }
    }
    for i in 0..items {
        set_at(cx, o, start + i, args.get(2 + i as usize))?;
    }
    set_length(cx, o, length + items - delete)?;
    Ok(removed)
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

fn sort<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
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

// ---- the methods that leave the array alone and answer with a new one, which is always a plain array without holes ----

fn to_reversed<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    let out = array_of_length(cx, length)?;
    copy(cx, out, 0, length, |scope, k| get_at(scope, o, length - 1 - k))?;
    Ok(out)
}

fn to_sorted<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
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

fn to_spliced<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    let (start, skip) = spliced(cx, &args, length)?;
    let items = args.len().saturating_sub(2) as u64;
    let total = length - skip + items;
    if total > MAX_LENGTH {
        return Err(cx.type_error("Invalid array length"));
    }
    let out = array_of_length(cx, total)?;
    copy(cx, out, 0, start, |scope, k| get_at(scope, o, k))?;
    for (i, item) in args.iter().skip(2).enumerate() {
        create_at(cx, out, start + i as u64, item)?;
    }
    copy(cx, out, start + items, total, |scope, k| get_at(scope, o, k - items + skip))?;
    Ok(out)
}

fn with<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    let n = cx.to_integer(args.get(0))?;
    let index = if n >= 0.0 { n } else { length as f64 + n };
    if index < 0.0 || index >= length as f64 {
        let text = shown(cx, args.get(0))?.map(|units| around("Invalid index : ", &units, ""));
        return Err(refuse(cx, ErrorKind::Range, text.as_deref()));
    }
    let index = index as u64;
    let out = array_of_length(cx, length)?;
    copy(cx, out, 0, index, |scope, k| get_at(scope, o, k))?;
    create_at(cx, out, index, args.get(1))?;
    copy(cx, out, index + 1, length, |scope, k| get_at(scope, o, k))?;
    Ok(out)
}

/// Gives the array `out` the elements `from..to`, in that order, each as `value` finds it in a scope of its own.
fn copy<S: Store>(
    cx: &Scope<'_, S>,
    out: Local,
    from: u64,
    to: u64,
    value: impl for<'a> Fn(&'a Scope<'_, S>, u64) -> Out<'a>,
) -> Result<(), Halt> {
    for k in from..to {
        let scope = cx.child();
        scope.charge(1)?;
        create_at(&scope, out, k, value(&scope, k)?)?;
    }
    Ok(())
}

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let join = cx.get(o, names::JOIN)?;
    if cx.is_callable(join) {
        return cx.call(join, o, &[]);
    }
    cx.call(cx.at(kept::OBJECT_TO_STRING), o, &[])
}
