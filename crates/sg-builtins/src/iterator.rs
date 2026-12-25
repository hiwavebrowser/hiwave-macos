//! `%IteratorPrototype%`, and the array iterator with the three methods of `Array.prototype` that make one.
use crate::{absent, absent_symbols, element, kept, length_of, Out};
use sg_vm::{intrinsic, names, Args, Attrs, Class, Halt, Key, Local, Scope, Store};

/// An array iterator's internal slots.
const ITERATED: u8 = 0;
const NEXT: u8 = 1;
const GIVES: u8 = 2;

const KEYS: i32 = 0;
const VALUES: i32 = 1;
const ENTRIES: i32 = 2;

/// What `%IteratorPrototype%` has in the language and not here yet, in V8's order.
const HELPERS: &[&str] = &["reduce", "toArray", "forEach", "some", "every", "find", "map", "filter", "take", "drop", "flatMap"];

/// After `Array.prototype` has its other methods: `keys`, `entries` and `values` are V8's next three.
pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let iterator_proto = cx.object()?;
    cx.keep(kept::ITERATOR_PROTO, iterator_proto);
    // V8's order. `constructor` and the tag are accessors there, so assigning to one is not a plain write either.
    absent_symbols(&cx, iterator_proto, &[names::CONSTRUCTOR])?;
    absent(&cx, iterator_proto, HELPERS)?;
    let itself = cx.function("[Symbol.iterator]", 0, this_iterator::<S>)?;
    cx.define(iterator_proto, Key::ITERATOR, itself, Attrs::HIDDEN)?;
    absent_symbols(&cx, iterator_proto, &[Key::TO_STRING_TAG, Key::DISPOSE])?;
    let proto = cx.object_with(iterator_proto, Class::Ordinary, 0)?;
    cx.keep(kept::ARRAY_ITERATOR_PROTO, proto);
    cx.method(proto, "next", 0, next::<S>)?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("Array Iterator")?, Attrs::CONFIGURABLE)?;
    let array_proto = cx.at(intrinsic::ARRAY_PROTO);
    cx.method(array_proto, "keys", 0, keys::<S>)?;
    cx.method(array_proto, "entries", 0, entries::<S>)?;
    cx.method(array_proto, "values", 0, values::<S>)?;
    // One function under two keys, and the iterator of every arguments object.
    let values = cx.get_named(array_proto, "values")?;
    cx.define(array_proto, Key::ITERATOR, values, Attrs::HIDDEN)?;
    cx.keep(intrinsic::ARRAY_VALUES, values);
    Ok(())
}

/// `%IteratorPrototype%[Symbol.iterator]`: an iterator is its own.
fn this_iterator<'s, S: Store>(_: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(args.this())
}

fn make<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, gives: i32) -> Out<'s> {
    let iterated = cx.to_object(args.this())?;
    let iterator = cx.object_with(cx.at(kept::ARRAY_ITERATOR_PROTO), Class::ArrayIterator, 3)?;
    cx.set_slot(iterator, ITERATED, iterated);
    cx.set_slot(iterator, NEXT, cx.int(0));
    cx.set_slot(iterator, GIVES, cx.int(gives));
    Ok(iterator)
}

fn keys<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    make(cx, &args, KEYS)
}

fn entries<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    make(cx, &args, ENTRIES)
}

fn values<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    make(cx, &args, VALUES)
}

/// `CreateIterResultObject`.
pub(crate) fn result<'s, S: Store>(cx: &'s Scope<'_, S>, value: Local, done: bool) -> Out<'s> {
    let result = cx.object()?;
    cx.define(result, names::VALUE, value, Attrs::DATA)?;
    cx.define(result, names::DONE, cx.boolean(done), Attrs::DATA)?;
    Ok(result)
}

/// `%ArrayIteratorPrototype%.next`.
fn next<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = args.this();
    if !cx.is_object(this) || cx.class(this) != Class::ArrayIterator {
        return Err(wrong_receiver(cx, this, "Array Iterator.prototype.next"));
    }
    let iterated = cx.slot(this, ITERATED)?;
    if cx.is_undefined(iterated) {
        return result(cx, cx.undefined(), true);
    }
    // The index is below 2^53: a number holds it exactly.
    let index = cx.to_number(cx.slot(this, NEXT)?)? as u64;
    if index >= length_of(cx, iterated)? {
        cx.set_slot(this, ITERATED, cx.undefined());
        return result(cx, cx.undefined(), true);
    }
    cx.set_slot(this, NEXT, cx.number((index + 1) as f64));
    let gives = cx.to_int32(cx.slot(this, GIVES)?)?;
    if gives == KEYS {
        return result(cx, cx.number(index as f64), false);
    }
    let value = cx.get(iterated, element(cx, index)?)?;
    if gives == VALUES {
        return result(cx, value, false);
    }
    let entry = cx.array_of(&[cx.number(index as f64), value])?;
    result(cx, entry, false)
}

/// The error for a method called on the wrong kind of `this`. V8's names the receiver; this one does not.
pub(crate) fn wrong_receiver<S: Store>(cx: &Scope<'_, S>, _this: Local, method: &str) -> Halt {
    cx.type_error(&format!("Method {method} called on incompatible receiver"))
}
