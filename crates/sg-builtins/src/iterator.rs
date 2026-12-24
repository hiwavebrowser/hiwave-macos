//! The iterators of arrays and of strings, and the prototype every iterator of the language inherits from.
use crate::{absent, absent_at, kept, length_of, element, Out};
use sg_vm::{intrinsic, names, symbols, Args, Attrs, Class, Halt, Local, Scope, Store};

/// What an array iterator gives of each element.
const KEYS: i32 = 0;
const VALUES: i32 = 1;
const ENTRIES: i32 = 2;

/// The names `Array.prototype[Symbol.unscopables]` has, which `with` would hide.
const UNSCOPABLE: &[&str] = &[
    "at", "copyWithin", "entries", "fill", "find", "findIndex", "findLast", "findLastIndex", "flat", "flatMap", "includes",
    "keys", "toReversed", "toSorted", "toSpliced", "values",
];

/// The helpers of `Iterator.prototype`, in the fork's order: not built.
const HELPERS: &[&str] =
    &["map", "filter", "take", "drop", "flatMap", "reduce", "toArray", "forEach", "some", "every", "find", "constructor"];

/// Call it after `Array.prototype` has its methods: the array's `Symbol.iterator` is its `values`.
pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.object()?;
    cx.keep(kept::ITERATOR_PROTO, proto);
    absent(&cx, proto, HELPERS)?;
    let this = cx.function("[Symbol.iterator]", 0, this::<S>)?;
    cx.define(proto, symbols::ITERATOR, this, Attrs::HIDDEN)?;
    absent_at(&cx, proto, symbols::TO_STRING_TAG)?;
    absent_at(&cx, proto, symbols::DISPOSE)?;

    for (register, tag, next) in [
        (kept::ARRAY_ITERATOR_PROTO, "Array Iterator", array_next::<S> as sg_vm::NativeFn<S>),
        (kept::STRING_ITERATOR_PROTO, "String Iterator", string_next::<S>),
    ] {
        let each = cx.child();
        let own = each.object_with(proto, Class::Ordinary, 0)?;
        each.keep(register, own);
        each.method(own, "next", 0, next)?;
        each.define(own, symbols::TO_STRING_TAG, each.string(tag)?, Attrs::CONFIGURABLE)?;
    }

    let array = cx.at(intrinsic::ARRAY_PROTO);
    // An array's iterator is its `values`, the one function under both keys, and an arguments object's too.
    let values = cx.get_named(array, "values")?;
    cx.define(array, symbols::ITERATOR, values, Attrs::HIDDEN)?;
    cx.keep(intrinsic::ARRAY_VALUES, values);
    let hidden = cx.object_with(cx.null(), Class::Ordinary, 0)?;
    for name in UNSCOPABLE {
        cx.define(hidden, cx.key(name)?, cx.boolean(true), Attrs::DATA)?;
    }
    cx.define(array, symbols::UNSCOPABLES, hidden, Attrs::CONFIGURABLE)?;

    let of_string = cx.function("[Symbol.iterator]", 0, string_iterator::<S>)?;
    cx.define(cx.at(intrinsic::STRING_PROTO), symbols::ITERATOR, of_string, Attrs::HIDDEN)
}

fn this<'s, S: Store>(_: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(args.this())
}

/// `CreateIterResultObject`.
fn result<'s, S: Store>(cx: &'s Scope<'_, S>, value: Local, done: bool) -> Out<'s> {
    let result = cx.object()?;
    cx.define(result, names::VALUE, value, Attrs::DATA)?;
    cx.define(result, names::DONE, cx.boolean(done), Attrs::DATA)?;
    Ok(result)
}

fn array_iterator<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, kind: i32) -> Out<'s> {
    let object = cx.to_object(args.this())?;
    let iterator = cx.object_with(cx.at(kept::ARRAY_ITERATOR_PROTO), Class::ArrayIterator, 3)?;
    cx.set_slot(iterator, 0, object);
    cx.set_slot(iterator, 1, cx.int(0));
    cx.set_slot(iterator, 2, cx.int(kind));
    Ok(iterator)
}

pub(crate) fn keys<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    array_iterator(cx, &args, KEYS)
}

pub(crate) fn values<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    array_iterator(cx, &args, VALUES)
}

pub(crate) fn entries<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    array_iterator(cx, &args, ENTRIES)
}

/// `%ArrayIteratorPrototype%.next`. The length is read at every step, so an array that grows is followed and one
/// that shrank ends the iterator for good.
fn array_next<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let iterator = args.this();
    if !cx.is_object(iterator) || cx.class(iterator) != Class::ArrayIterator {
        return Err(cx.type_error("next method called on an object that is not an Array Iterator"));
    }
    let object = cx.slot(iterator, 0)?;
    if cx.is_undefined(object) {
        return result(cx, cx.undefined(), true);
    }
    let index = cx.to_number(cx.slot(iterator, 1)?)?;
    let kind = cx.to_int32(cx.slot(iterator, 2)?)?;
    let length = length_of(cx, object)?;
    if index >= length as f64 {
        cx.set_slot(iterator, 0, cx.undefined());
        return result(cx, cx.undefined(), true);
    }
    cx.set_slot(iterator, 1, cx.number(index + 1.0));
    let key = cx.number(index);
    if kind == KEYS {
        return result(cx, key, false);
    }
    let value = cx.get(object, element(cx, index as u64)?)?;
    if kind == VALUES {
        return result(cx, value, false);
    }
    result(cx, cx.array_of(&[key, value])?, false)
}

/// `String.prototype[Symbol.iterator]`.
fn string_iterator<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if cx.is_nullish(args.this()) {
        return Err(cx.type_error("String.prototype[Symbol.iterator] called on null or undefined"));
    }
    let string = cx.to_string(args.this())?;
    let iterator = cx.object_with(cx.at(kept::STRING_ITERATOR_PROTO), Class::StringIterator, 2)?;
    cx.set_slot(iterator, 0, string);
    cx.set_slot(iterator, 1, cx.int(0));
    Ok(iterator)
}

/// `%StringIteratorPrototype%.next`: one code point at a time, a lone surrogate by itself.
fn string_next<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let iterator = args.this();
    if !cx.is_object(iterator) || cx.class(iterator) != Class::StringIterator {
        return Err(cx.type_error("next method called on an object that is not a String Iterator"));
    }
    let string = cx.slot(iterator, 0)?;
    if cx.is_undefined(string) {
        return result(cx, cx.undefined(), true);
    }
    let units = cx.units(string);
    let at = cx.to_number(cx.slot(iterator, 1)?)? as usize;
    let Some(&first) = units.get(at) else {
        cx.set_slot(iterator, 0, cx.undefined());
        return result(cx, cx.undefined(), true);
    };
    let pair = (0xD800..0xDC00).contains(&first) && units.get(at + 1).is_some_and(|low| (0xDC00..0xE000).contains(low));
    let end = at + if pair { 2 } else { 1 };
    cx.set_slot(iterator, 1, cx.number(end as f64));
    result(cx, cx.string_units(&units[at..end])?, false)
}
