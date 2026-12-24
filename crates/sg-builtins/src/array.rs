//! `Array` and `Array.prototype`.
//!
//! Every method here is the specification's generic algorithm: it reads and writes through the object's own
//! `[[Get]]`, `[[Set]]`, `[[HasProperty]]` and `[[Delete]]`, so it is right for any object and fast for none. The
//! fast paths come with the heap's element kinds.
use crate::{absent_at, built, constructor, create_from, element, kept, lacking, length_of, link, members, Out};
use sg_vm::{intrinsic, names, symbols, Args, Attrs, Class, Halt, Key, Kind, Local, Scope, Store};

/// `2^53 - 1`: the longest an array-like may be.
const MAX_LENGTH: u64 = 9_007_199_254_740_991;

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.at(intrinsic::ARRAY_PROTO);
    let statics = [lacking("from"), built("isArray", 1, is_array::<S>), built("of", 0, of::<S>), lacking("fromAsync")];
    let array = constructor(&cx, "Array", 1, construct::<S>, proto, &statics)?;
    cx.keep(kept::ARRAY, array);
    let species = cx.function("get [Symbol.species]", 0, species::<S>)?;
    cx.define_accessor(array, symbols::SPECIES, species, cx.undefined(), Attrs::CONFIGURABLE)?;
    let on_prototype = [
        built("at", 1, at::<S>),
        built("concat", 1, concat::<S>),
        lacking("copyWithin"),
        lacking("entries"),
        built("every", 1, every::<S>),
        built("fill", 1, fill::<S>),
        built("filter", 1, filter::<S>),
        built("find", 1, find::<S>),
        built("findIndex", 1, find_index::<S>),
        built("findLast", 1, find_last::<S>),
        built("findLastIndex", 1, find_last_index::<S>),
        lacking("flat"),
        lacking("flatMap"),
        built("forEach", 1, for_each::<S>),
        built("includes", 1, includes::<S>),
        built("indexOf", 1, index_of::<S>),
        built("join", 1, join::<S>),
        lacking("keys"),
        built("lastIndexOf", 1, last_index_of::<S>),
        built("map", 1, map::<S>),
        built("pop", 0, pop::<S>),
        built("push", 1, push::<S>),
        built("reduce", 1, reduce::<S>),
        built("reduceRight", 1, reduce_right::<S>),
        built("reverse", 0, reverse::<S>),
        built("shift", 0, shift::<S>),
        built("slice", 2, slice::<S>),
        built("some", 1, some::<S>),
        built("sort", 1, sort::<S>),
        built("splice", 2, splice::<S>),
        lacking("toLocaleString"),
        lacking("toReversed"),
        lacking("toSorted"),
        lacking("toSpliced"),
        built("unshift", 1, unshift::<S>),
        lacking("with"),
        built("toString", 0, to_string::<S>),
        built("values", 0, values::<S>),
    ];
    members(&cx, proto, &on_prototype)?;
    link(&cx, proto, array)?;
    // An array's iterator is its `values`, the one function under both keys, and an arguments object's too.
    let values = cx.get_named(proto, "values")?;
    cx.define(proto, symbols::ITERATOR, values, Attrs::HIDDEN)?;
    cx.keep(intrinsic::ARRAY_VALUES, values);
    absent_at(&cx, proto, symbols::UNSCOPABLES)
}

fn species<'s, S: Store>(_: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(args.this())
}

/// The function is there, so that what holds it can be compared and listed; iterators are not built yet.
fn values<'s, S: Store>(_: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> {
    Err(Halt::Unsupported("array iterator"))
}

// ---- the pieces every method is made of ----

fn get_at<'s, S: Store>(cx: &'s Scope<'_, S>, object: Local, index: u64) -> Out<'s> {
    cx.get(object, element(cx, index)?)
}

fn has_at<S: Store>(cx: &Scope<'_, S>, object: Local, index: u64) -> Result<bool, Halt> {
    cx.has(object, element(cx, index)?)
}

fn set_at<S: Store>(cx: &Scope<'_, S>, object: Local, index: u64, value: Local) -> Result<(), Halt> {
    cx.set(object, element(cx, index)?, value)
}

/// `DeletePropertyOrThrow`.
fn delete_at<S: Store>(cx: &Scope<'_, S>, object: Local, index: u64) -> Result<(), Halt> {
    if cx.delete(object, element(cx, index)?)? {
        Ok(())
    } else {
        Err(cx.type_error("Cannot delete property"))
    }
}

/// `CreateDataPropertyOrThrow`.
fn create_at<S: Store>(cx: &Scope<'_, S>, object: Local, index: u64, value: Local) -> Result<(), Halt> {
    if cx.create(object, element(cx, index)?, value)? {
        Ok(())
    } else {
        Err(cx.type_error("Cannot add property, object is not extensible"))
    }
}

fn set_length<S: Store>(cx: &Scope<'_, S>, object: Local, length: u64) -> Result<(), Halt> {
    cx.set(object, names::LENGTH, cx.number(length as f64))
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

/// `ArraySpeciesCreate`.
fn species_create<'s, S: Store>(cx: &'s Scope<'_, S>, original: Local, length: u64) -> Out<'s> {
    if !cx.is_array(original) {
        return array_of_length(cx, length);
    }
    let mut c = cx.get(original, names::CONSTRUCTOR)?;
    if cx.is_object(c) {
        c = cx.get(c, symbols::SPECIES)?;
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

fn callback<'s, S: Store>(cx: &Scope<'_, S>, args: &Args<'s>) -> Result<Local<'s>, Halt> {
    let f = args.get(0);
    if cx.is_callable(f) {
        Ok(f)
    } else {
        Err(cx.type_error("the callback is not a function"))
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

fn of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let length = args.len() as u64;
    let c = args.this();
    let array = if cx.is_constructor(c) { cx.construct(c, &[cx.number(length as f64)])? } else { array_of_length(cx, length)? };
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
    let o = cx.to_object(args.this())?;
    let out = species_create(cx, o, 0)?;
    let mut n: u64 = 0;
    for i in 0..=args.len() {
        let item = if i == 0 { o } else { args.get(i - 1) };
        if spreadable(cx, item)? {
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

/// `IsConcatSpreadable`.
fn spreadable<S: Store>(cx: &Scope<'_, S>, item: Local) -> Result<bool, Halt> {
    if !cx.is_object(item) {
        return Ok(false);
    }
    let scope = cx.child();
    let asked = scope.get(item, symbols::IS_CONCAT_SPREADABLE)?;
    Ok(if scope.is_undefined(asked) { scope.is_array(item) } else { scope.to_boolean(asked) })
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
    let o = cx.to_object(args.this())?;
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
    let o = cx.to_object(args.this())?;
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
    let o = cx.to_object(args.this())?;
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
    let mut text: Vec<u16> = Vec::new();
    for k in 0..length {
        let scope = cx.child();
        scope.charge(1)?;
        if k > 0 {
            text.extend(&separator);
        }
        let value = get_at(&scope, o, k)?;
        if !scope.is_nullish(value) {
            text.extend(scope.to_units(value)?);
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
        return Err(cx.type_error("Pushing these elements makes the array longer than it can be"));
    }
    for item in args.iter() {
        set_at(cx, o, length, item)?;
        length += 1;
    }
    set_length(cx, o, length)?;
    Ok(cx.number(length as f64))
}

fn reduce_via<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, backwards: bool) -> Out<'s> {
    let o = cx.to_object(args.this())?;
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

/// Moves the elements `from..length` so that they start at `to`, keeping holes as holes.
fn move_elements<S: Store>(cx: &Scope<'_, S>, o: Local, from: u64, to: u64, length: u64) -> Result<(), Halt> {
    let count = length - from;
    for i in 0..count {
        // Towards the start the first element moves first; towards the end the last does.
        let i = if to < from { i } else { count - 1 - i };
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
    move_elements(cx, o, 1, 0, length)?;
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
            return Err(cx.type_error("Adding these elements makes the array longer than it can be"));
        }
        move_elements(cx, o, 0, count, length)?;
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

fn splice<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    let start = relative(cx, args.get(0), length)?;
    let items = args.len().saturating_sub(2) as u64;
    let delete = match args.len() {
        0 => 0,
        1 => length - start,
        _ => (cx.to_integer(args.get(1))?.max(0.0) as u64).min(length - start),
    };
    if length + items - delete > MAX_LENGTH {
        return Err(cx.type_error("Adding these elements makes the array longer than it can be"));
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
        move_elements(cx, o, start + delete, start + items, length)?;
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

/// `SortCompare` for two values that are not `undefined`: whether `a` goes after `b`. `sort` keeps the `undefined`
/// ones out of what it compares and puts them last itself.
fn after<S: Store>(cx: &Scope<'_, S>, compare: Local, a: Local, b: Local) -> Result<bool, Halt> {
    if cx.is_undefined(compare) {
        let (x, y) = (cx.to_units(a)?, cx.to_units(b)?);
        return Ok(x > y);
    }
    let scope = cx.child();
    let answer = scope.call(compare, scope.undefined(), &[a, b])?;
    Ok(scope.to_number(answer)? > 0.0)
}

fn sort<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let compare = args.get(0);
    if !cx.is_undefined(compare) && !cx.is_callable(compare) {
        return Err(cx.type_error("The comparison function must be either a function or undefined"));
    }
    let o = cx.to_object(args.this())?;
    let length = length_of(cx, o)?;
    // The elements that are there, in a list of their own: the comparator may change the array.
    let list = cx.array()?;
    let mut present: u32 = 0;
    let mut undefineds: u64 = 0;
    for k in 0..length {
        let scope = cx.child();
        scope.charge(1)?;
        if has_at(&scope, o, k)? {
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
    }
    // A merge sort over positions in `list`: stable, and each comparison roots only its two values.
    let mut order: Vec<u32> = (0..present).collect();
    let mut spare = order.clone();
    let mut width = 1;
    while width < order.len() {
        for start in (0..order.len()).step_by(2 * width) {
            let middle = (start + width).min(order.len());
            let end = (start + 2 * width).min(order.len());
            let (mut left, mut right, mut out) = (start, middle, start);
            while left < middle && right < end {
                let scope = cx.child();
                scope.charge(1)?;
                let a = scope.get(list, Key::Index(order[left]))?;
                let b = scope.get(list, Key::Index(order[right]))?;
                // The right one goes first only when the left one must come after it.
                if after(&scope, compare, a, b)? {
                    spare[out] = order[right];
                    right += 1;
                } else {
                    spare[out] = order[left];
                    left += 1;
                }
                out += 1;
            }
            spare[out..out + (middle - left)].copy_from_slice(&order[left..middle]);
            out += middle - left;
            spare[out..out + (end - right)].copy_from_slice(&order[right..end]);
        }
        std::mem::swap(&mut order, &mut spare);
        width *= 2;
    }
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

fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let o = cx.to_object(args.this())?;
    let join = cx.get(o, names::JOIN)?;
    if cx.is_callable(join) {
        return cx.call(join, o, &[]);
    }
    cx.call(cx.at(kept::OBJECT_TO_STRING), o, &[])
}
