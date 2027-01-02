//! The array iterator with the three methods of `Array.prototype` that make one, and [`Iteration`], with which a
//! function of the library goes through what it is given. `Iterator` and `%IteratorPrototype%` are in [`helper`].
mod helper;

use crate::message::{complain, wrong_method, wrong_value};
use crate::{element, kept, length_of, Out};
use sg_vm::{intrinsic, names, Args, Attrs, Class, Halt, Key, Local, Scope, Store};

/// An array iterator's internal slots.
const ITERATED: u8 = 0;
const NEXT: u8 = 1;
const GIVES: u8 = 2;

pub(crate) const KEYS: i32 = 0;
pub(crate) const VALUES: i32 = 1;
pub(crate) const ENTRIES: i32 = 2;

/// After `Array.prototype` has its other methods: `keys`, `entries` and `values` are V8's next three.
pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    helper::install(&cx)?;
    let proto = cx.object_with(cx.at(kept::ITERATOR_PROTO), Class::Ordinary, 0)?;
    cx.keep(kept::ARRAY_ITERATOR_PROTO, proto);
    cx.method(proto, "next", 0, next::<S>)?;
    cx.keep(kept::ARRAY_ITERATOR_NEXT, cx.get_named(proto, "next")?);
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

fn make<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, gives: i32) -> Out<'s> {
    iterate(cx, cx.to_object(args.this())?, gives)
}

/// `CreateArrayIterator`.
pub(crate) fn iterate<'s, S: Store>(cx: &'s Scope<'_, S>, iterated: Local, gives: i32) -> Out<'s> {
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
    let length = if cx.class(iterated).element_size().is_some() {
        // Its own length, whatever a `length` property says.
        let Some(view) = cx.view(iterated) else {
            return Err(cx.type_error("Cannot perform Array Iterator.prototype.next on a detached or out-of-bounds ArrayBuffer"));
        };
        view.length
    } else {
        length_of(cx, iterated)?
    };
    if index >= length {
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

/// The error for a method called on the wrong kind of `this`.
pub(crate) fn wrong_receiver<S: Store>(cx: &Scope<'_, S>, this: Local, method: &str) -> Halt {
    complain(cx, &format!("Method {method} called on incompatible receiver "), this, "")
}

/// The error for a value that has no iterator, where a function of the library needs one.
pub(crate) fn not_iterable<S: Store>(cx: &Scope<'_, S>, value: Local) -> Halt {
    wrong_value(cx, value, " is not iterable (cannot read property Symbol(Symbol.iterator))")
}

/// `GetMethod`: `None` where the property is `undefined` or `null`.
pub(crate) fn method<'s, S: Store>(cx: &'s Scope<'_, S>, value: Local, key: Key) -> Result<Option<Local<'s>>, Halt> {
    let method = cx.get(value, key)?;
    if cx.is_nullish(method) {
        Ok(None)
    } else if cx.is_callable(method) {
        Ok(Some(method))
    } else {
        Err(wrong_method(cx, method, key, value))
    }
}

/// An iterable as a function of the library goes through it: the iterator, and its `next` as it was at the start.
/// Open it, take [`Iteration::step`] until that gives `None`, and hand what goes wrong with a value meanwhile to
/// [`Iteration::close`]. An error from the iterator itself (opening it, or a step) is thrown as it is: an iterator
/// that failed is not told to close.
#[derive(Clone, Copy)]
pub(crate) struct Iteration<'s> {
    iterator: Local<'s>,
    next: Local<'s>,
}

impl<'s> Iteration<'s> {
    /// `GetIterator(value, sync)`.
    pub(crate) fn open<S: Store>(cx: &'s Scope<'_, S>, value: Local) -> Result<Self, Halt> {
        let method = if cx.is_nullish(value) { cx.undefined() } else { cx.get(value, Key::ITERATOR)? };
        if !cx.is_callable(method) {
            return Err(not_iterable(cx, value));
        }
        Self::open_with(cx, value, method)
    }

    /// `GetIteratorFromMethod`: as [`Iteration::open`], for a caller that has read the value's `Symbol.iterator`
    /// itself and found a function there.
    pub(crate) fn open_with<S: Store>(cx: &'s Scope<'_, S>, value: Local, method: Local) -> Result<Self, Halt> {
        let iterator = cx.call(method, value, &[])?;
        if !cx.is_object(iterator) {
            return Err(cx.type_error("Result of the Symbol.iterator method is not an object"));
        }
        Self::direct(cx, iterator)
    }

    /// `GetIteratorDirect`: `iterator` is the iterator itself.
    pub(crate) fn direct<S: Store>(cx: &'s Scope<'_, S>, iterator: Local<'s>) -> Result<Self, Halt> {
        Ok(Iteration { iterator, next: cx.get(iterator, names::NEXT)? })
    }

    /// Whether `next` is a function. [`Iteration::step`] says so itself, in the words most functions have for it.
    pub(crate) fn can_step<S: Store>(&self, cx: &Scope<'_, S>) -> bool {
        cx.is_callable(self.next)
    }

    /// An iterator the caller got in another way than from an iterable, and its `next`.
    pub(crate) fn of(iterator: Local<'s>, next: Local<'s>) -> Self {
        Iteration { iterator, next }
    }

    /// `IteratorStepValue`: the next value, or `None` when the iterator says it is done. `cx` is a scope for this
    /// turn alone, so that a long iteration keeps no more roots than a short one.
    pub(crate) fn step<'a, S: Store>(&self, cx: &'a Scope<'_, S>) -> Result<Option<Local<'a>>, Halt> {
        match self.advance(cx)? {
            Some(result) => cx.get(result, names::VALUE).map(Some),
            None => Ok(None),
        }
    }

    /// `IteratorStep`: what `next` returned, whose value is not read, or `None` when the iterator says it is done.
    fn advance<'a, S: Store>(&self, cx: &'a Scope<'_, S>) -> Result<Option<Local<'a>>, Halt> {
        cx.charge(1)?;
        if !cx.is_callable(self.next) {
            return Err(wrong_value(cx, self.next, " is not a function"));
        }
        let result = cx.call(self.next, self.iterator, &[])?;
        if !cx.is_object(result) {
            return Err(complain(cx, "Iterator result ", result, " is not an object"));
        }
        let done = cx.to_boolean(cx.get(result, names::DONE)?);
        Ok((!done).then_some(result))
    }

    /// `IteratorClose` when the function has its answer before the iterator is done.
    pub(crate) fn finish<S: Store>(&self, cx: &Scope<'_, S>) -> Result<(), Halt> {
        let method = cx.get(self.iterator, names::RETURN)?;
        if cx.is_nullish(method) {
            return Ok(());
        }
        if !cx.is_callable(method) {
            return Err(wrong_value(cx, method, " is not a function"));
        }
        let result = cx.call(method, self.iterator, &[])?;
        if !cx.is_object(result) {
            return Err(cx.type_error("return called on non-object"));
        }
        Ok(())
    }

    /// `IteratorClose` when `halt` ends the iteration, and what the function returns then. An error the program can
    /// catch closes the iterator, and nothing that closing throws takes its place; what stops the program does not.
    pub(crate) fn close<S: Store>(&self, cx: &Scope<'_, S>, halt: Halt) -> Halt {
        if !matches!(halt, Halt::Throw) {
            return halt;
        }
        let scope = cx.child();
        let close = || -> Result<Halt, Halt> {
            let thrown = scope.caught()?;
            let place = scope.vm().keep_throw();
            let closed = scope.get(self.iterator, names::RETURN).and_then(|method| {
                if scope.is_callable(method) {
                    scope.call(method, self.iterator, &[])?;
                }
                Ok(())
            });
            match closed {
                Err(Halt::Throw) => {
                    scope.caught()?;
                }
                Err(halt) => return Err(halt),
                Ok(()) => {}
            }
            scope.vm().put_throw(place);
            Ok(scope.throw(thrown))
        };
        close().unwrap_or_else(|halt| halt)
    }
}
