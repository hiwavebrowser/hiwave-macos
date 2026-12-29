//! `Iterator`, `%IteratorPrototype%` with its methods, the helper objects that its lazy methods and `Iterator.concat`
//! return, and what `Iterator.from` puts around an iterator from elsewhere.
//!
//! The language describes a helper as a generator. Here it is an object whose slots hold how far it is, and each
//! `next` goes on from there. While it is at work, its `next` and `return` refuse to be called again.
use super::{method, result, wrong_receiver, Iteration};
use crate::message::{complain, complain_after, key_text, register, tell, wrong_value, Part};
use crate::object::{about_key, refused_assignment};
use crate::{built, constructor, create_from, kept, members, Out};
use sg_vm::{names, Args, Attrs, Class, ErrorKind, Halt, Key, Local, Scope, Store};

/// A helper's slots. What it does:
const KIND: u8 = 0;
const STATE: u8 = 1;
/// The iterator it reads from, and in the slot after it that one's `next`. `Iterator.concat`'s has none before its
/// first and between two.
const SOURCE: u8 = 2;
/// The program's function; for `take` and `drop` how many are left; for `concat` the values in a row, each followed by
/// its `Symbol.iterator`.
const BY: u8 = 4;
/// How often the function was called; for `concat` the place in the row.
const COUNT: u8 = 5;
/// The iterator `flatMap` is inside of, and its `next`.
const INNER: u8 = 6;
const SLOTS: u8 = 8;

const MAP: i32 = 0;
const FILTER: i32 = 1;
const TAKE: i32 = 2;
const DROP: i32 = 3;
const FLAT_MAP: i32 = 4;
const CONCAT: i32 = 5;

/// Nothing was asked of it yet.
const NEW: i32 = 0;
/// It gave a value and waits.
const WAITING: i32 = 1;
const RUNNING: i32 = 2;
const DONE: i32 = 3;

pub(super) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.object()?;
    cx.keep(kept::ITERATOR_PROTO, proto);
    let iterator = constructor(&cx, "Iterator", 0, construct::<S>, proto, &[built("from", 1, from::<S>), built("concat", 0, concat::<S>)])?;
    // Accessors, so that a program which assigned these two before the language had them still can.
    let getter = cx.closure("get constructor", 0, get_constructor::<S>, false, 1)?;
    cx.set_slot(getter, 0, iterator);
    let setter = cx.function("set constructor", 1, set_constructor::<S>)?;
    cx.define_accessor(proto, names::CONSTRUCTOR, getter, setter, Attrs::CONFIGURABLE)?;
    members(
        &cx,
        proto,
        &[
            built("reduce", 1, reduce::<S>),
            built("toArray", 0, to_array::<S>),
            built("forEach", 1, for_each::<S>),
            built("some", 1, some::<S>),
            built("every", 1, every::<S>),
            built("find", 1, find::<S>),
            built("map", 1, map::<S>),
            built("filter", 1, filter::<S>),
            built("take", 1, take::<S>),
            built("drop", 1, drop::<S>),
            built("flatMap", 1, flat_map::<S>),
        ],
    )?;
    cx.define(proto, Key::ITERATOR, cx.function("[Symbol.iterator]", 0, itself::<S>)?, Attrs::HIDDEN)?;
    let getter = cx.function("get [Symbol.toStringTag]", 0, get_tag::<S>)?;
    let setter = cx.function("set [Symbol.toStringTag]", 1, set_tag::<S>)?;
    cx.define_accessor(proto, Key::TO_STRING_TAG, getter, setter, Attrs::CONFIGURABLE)?;
    cx.define(proto, Key::DISPOSE, cx.function("[Symbol.dispose]", 0, dispose::<S>)?, Attrs::HIDDEN)?;

    let helper = cx.object_with(proto, Class::Ordinary, 0)?;
    cx.keep(kept::ITERATOR_HELPER_PROTO, helper);
    members(&cx, helper, &[built("next", 0, helper_next::<S>), built("return", 0, helper_return::<S>)])?;
    cx.define(helper, Key::TO_STRING_TAG, cx.string("Iterator Helper")?, Attrs::CONFIGURABLE)?;
    let wrapped = cx.object_with(proto, Class::Ordinary, 0)?;
    cx.keep(kept::WRAPPED_ITERATOR_PROTO, wrapped);
    members(&cx, wrapped, &[built("next", 0, wrapped_next::<S>), built("return", 0, wrapped_return::<S>)])
}

// ---- `Iterator` ----

/// For classes to extend only.
fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    match args.new_target() {
        None => Err(cx.type_error("Constructor Iterator requires 'new'")),
        Some(target) if cx.same(target, args.callee()) => Err(cx.type_error("Abstract class Iterator not directly constructable")),
        Some(_) => create_from(cx, &args, kept::ITERATOR_PROTO, Class::Ordinary, 0),
    }
}

/// `GetIteratorFlattenable`: an iterable's iterator, or the object itself where it is none. Of the primitives only a
/// string is taken, and only if `strings`; `name` is for the message about another.
fn flattened<'s, S: Store>(cx: &'s Scope<'_, S>, value: Local<'s>, strings: bool, name: &str) -> Result<Iteration<'s>, Halt> {
    if !cx.is_object(value) && !(strings && cx.is_string(value)) {
        return Err(cx.type_error(&format!("{name} called on non-object")));
    }
    let iterator = match method(cx, value, Key::ITERATOR)? {
        Some(method) => cx.call(method, value, &[])?,
        None => value,
    };
    if !cx.is_object(iterator) {
        return Err(complain(cx, "", value, " is not iterable"));
    }
    Iteration::direct(cx, iterator)
}

/// Whether `object` inherits from `Iterator.prototype`.
fn is_iterator<S: Store>(cx: &Scope<'_, S>, object: Local) -> Result<bool, Halt> {
    let at = register(cx, object)?;
    let mut steps = 0usize;
    loop {
        steps += 1;
        if steps > 10_000 {
            return Err(cx.range_error("Maximum call stack size exceeded"));
        }
        let each = cx.child();
        each.charge(1)?;
        let proto = each.proto(at)?;
        if !each.is_object(proto) {
            return Ok(false);
        }
        if each.same(proto, each.at(kept::ITERATOR_PROTO)) {
            return Ok(true);
        }
        each.assign(at, proto);
    }
}

fn from<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let source = flattened(cx, args.get(0), true, "Iterator.from")?;
    if is_iterator(cx, source.iterator)? {
        return Ok(source.iterator);
    }
    let wrapped = cx.object_with(cx.at(kept::WRAPPED_ITERATOR_PROTO), Class::WrappedIterator, 2)?;
    cx.set_slot(wrapped, 0, source.iterator);
    cx.set_slot(wrapped, 1, source.next);
    Ok(wrapped)
}

fn concat<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let row = cx.array()?;
    let mut places = 0..;
    for value in args.iter() {
        let each = cx.child();
        each.charge(1)?;
        if !each.is_object(value) {
            return Err(each.type_error("Iterator.concat called on non-object"));
        }
        let Some(method) = method(&each, value, Key::ITERATOR)? else {
            return Err(complain(&each, "", value, " is not iterable"));
        };
        for (item, place) in [value, method].into_iter().zip(&mut places) {
            each.define(row, Key::Index(place), item, Attrs::DATA)?;
        }
    }
    let none = Iteration::of(cx.undefined(), cx.undefined());
    lazy(cx, CONCAT, none, row)
}

// ---- what `%IteratorPrototype%` has besides the methods ----

fn itself<'s, S: Store>(_: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(args.this())
}

fn dispose<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = args.this();
    if cx.is_nullish(this) {
        let what = if cx.is_undefined(this) { "undefined" } else { "null" };
        return Err(cx.type_error(&format!("Cannot read properties of {what} (reading 'return')")));
    }
    if let Some(method) = method(cx, this, names::RETURN)? {
        cx.call(method, this, &[])?;
    }
    Ok(cx.undefined())
}

fn get_constructor<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    cx.slot(args.callee(), 0)
}

fn get_tag<'s, S: Store>(cx: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> {
    cx.string("Iterator")
}

fn set_constructor<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    set_inherited(cx, &args, names::CONSTRUCTOR, ".constructor")
}

fn set_tag<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    set_inherited(cx, &args, Key::TO_STRING_TAG, "[Symbol.toStringTag]")
}

/// `SetterThatIgnoresPrototypeProperties`: assigning acts as if `%IteratorPrototype%` had a read-only property that an
/// object can put one of its own over all the same.
fn set_inherited<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, key: Key, name: &str) -> Out<'s> {
    let (this, value) = (args.this(), args.get(0));
    if !cx.is_object(this) {
        return Err(cx.type_error(&format!("set Iterator.prototype{name} called on non-object")));
    }
    if cx.same(this, cx.at(kept::ITERATOR_PROTO)) {
        let mut before: Vec<u16> = "Cannot assign to read only property '".encode_utf16().collect();
        before.extend(key_text(cx, key)?);
        before.extend("' of object '".encode_utf16());
        return Err(complain_after(cx, &before, this, "'"));
    }
    if !cx.has_own(this, key)? {
        if !cx.create(this, key, value)? {
            return Err(about_key(cx, "Cannot define property ", key, ", object is not extensible"));
        }
    } else if !cx.set_as(this, key, value, this)? {
        return Err(refused_assignment(cx, this, key, false));
    }
    Ok(cx.undefined())
}

// ---- the methods that go through the iterator at once ----

fn this_object<'s, S: Store>(cx: &Scope<'_, S>, args: &Args<'s>, name: &str) -> Out<'s> {
    if cx.is_object(args.this()) {
        Ok(args.this())
    } else {
        Err(cx.type_error(&format!("Iterator.prototype.{name} called on non-object")))
    }
}

/// `this`, and the function that is the first argument. Anything else there closes the iterator before its `next` was
/// even read.
fn with_function<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, name: &str) -> Result<(Iteration<'s>, Local<'s>), Halt> {
    let (this, f) = (this_object(cx, args, name)?, args.get(0));
    if !cx.is_callable(f) {
        let unread = Iteration::of(this, cx.undefined());
        // Chrome's `flatMap` says it of itself.
        let halt = match name {
            "flatMap" => cx.type_error("Iterator.prototype.flatMap is not a function"),
            _ => wrong_value(cx, f, " is not a function"),
        };
        return Err(unread.close(cx, halt));
    }
    Ok((Iteration::direct(cx, this)?, f))
}

fn reduce<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (source, f) = with_function(cx, &args, "reduce")?;
    let sum = cx.string("")?;
    let mut count = 0.0;
    if args.len() >= 2 {
        cx.assign(sum, args.get(1));
    } else {
        let each = cx.child();
        let Some(first) = source.step(&each)? else {
            return Err(each.type_error("Reduce of a done iterator with no initial value"));
        };
        each.assign(sum, first);
        count = 1.0;
    }
    loop {
        let each = cx.child();
        let Some(value) = source.step(&each)? else { return Ok(sum) };
        let answer = each.call(f, each.undefined(), &[sum, value, each.number(count)]).map_err(|halt| source.close(&each, halt))?;
        each.assign(sum, answer);
        count += 1.0;
    }
}

fn to_array<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let source = Iteration::direct(cx, this_object(cx, &args, "toArray")?)?;
    let array = cx.array()?;
    for place in 0..u32::MAX {
        let each = cx.child();
        let Some(value) = source.step(&each)? else { return Ok(array) };
        each.define(array, Key::Index(place), value, Attrs::DATA)?;
    }
    Err(Halt::Unsupported("an array longer than an array can be"))
}

/// Calls the function for each value until its answer, as a boolean, is `wanted`. Then it closes the iterator and gives
/// that value.
fn until<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, name: &str, wanted: Option<bool>) -> Result<Option<Local<'s>>, Halt> {
    let (source, f) = with_function(cx, args, name)?;
    let found = cx.string("")?;
    let mut count = 0.0;
    loop {
        let each = cx.child();
        let Some(value) = source.step(&each)? else { return Ok(None) };
        let answer = each.call(f, each.undefined(), &[value, each.number(count)]).map_err(|halt| source.close(&each, halt))?;
        if wanted == Some(each.to_boolean(answer)) {
            each.assign(found, value);
            source.finish(&each)?;
            return Ok(Some(found));
        }
        count += 1.0;
    }
}

fn for_each<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    until(cx, &args, "forEach", None)?;
    Ok(cx.undefined())
}

fn some<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.boolean(until(cx, &args, "some", Some(true))?.is_some()))
}

fn every<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.boolean(until(cx, &args, "every", Some(false))?.is_none()))
}

fn find<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(until(cx, &args, "find", Some(true))?.unwrap_or(cx.undefined()))
}

// ---- the lazy methods ----

fn lazy<'s, S: Store>(cx: &'s Scope<'_, S>, kind: i32, source: Iteration<'s>, by: Local) -> Out<'s> {
    let helper = cx.object_with(cx.at(kept::ITERATOR_HELPER_PROTO), Class::IteratorHelper, SLOTS)?;
    cx.set_slot(helper, KIND, cx.int(kind));
    cx.set_slot(helper, STATE, cx.int(NEW));
    put_iteration(cx, helper, SOURCE, source);
    cx.set_slot(helper, BY, by);
    cx.set_slot(helper, COUNT, cx.int(0));
    Ok(helper)
}

fn map<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (source, f) = with_function(cx, &args, "map")?;
    lazy(cx, MAP, source, f)
}

fn filter<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (source, f) = with_function(cx, &args, "filter")?;
    lazy(cx, FILTER, source, f)
}

fn flat_map<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (source, f) = with_function(cx, &args, "flatMap")?;
    lazy(cx, FLAT_MAP, source, f)
}

fn take<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    with_limit(cx, &args, "take", TAKE)
}

fn drop<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    with_limit(cx, &args, "drop", DROP)
}

fn with_limit<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, name: &str, kind: i32) -> Out<'s> {
    let (this, given) = (this_object(cx, args, name)?, args.get(0));
    let unread = Iteration::of(this, cx.undefined());
    let limit = cx.to_number(given).map_err(|halt| unread.close(cx, halt))?.trunc();
    if limit.is_nan() || limit < 0.0 {
        return Err(unread.close(cx, tell(cx, ErrorKind::Range, &[Part::Value(given), Part::Text(" must be positive")])));
    }
    lazy(cx, kind, Iteration::direct(cx, this)?, cx.number(limit))
}

// ---- the helper object ----

/// `this` as a helper, and how far it is.
fn helper_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, name: &str) -> Result<(Local<'s>, i32), Halt> {
    let this = args.this();
    if !cx.is_object(this) || cx.class(this) != Class::IteratorHelper {
        return Err(wrong_receiver(cx, this, &format!("Iterator Helper.prototype.{name}")));
    }
    match cx.to_int32(cx.slot(this, STATE)?)? {
        RUNNING => Err(cx.type_error("Generator is already running")),
        state => Ok((this, state)),
    }
}

/// It will not go on: what it held can go.
fn end<S: Store>(cx: &Scope<'_, S>, helper: Local) {
    cx.set_slot(helper, STATE, cx.int(DONE));
    for slot in SOURCE..SLOTS {
        cx.set_slot(helper, slot, cx.undefined());
    }
}

fn iteration_in<'s, S: Store>(cx: &'s Scope<'_, S>, helper: Local, slot: u8) -> Result<Iteration<'s>, Halt> {
    Ok(Iteration::of(cx.slot(helper, slot)?, cx.slot(helper, slot + 1)?))
}

fn put_iteration<S: Store>(cx: &Scope<'_, S>, helper: Local, slot: u8, iteration: Iteration) {
    cx.set_slot(helper, slot, iteration.iterator);
    cx.set_slot(helper, slot + 1, iteration.next);
}

fn helper_next<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (helper, state) = helper_of(cx, &args, "next")?;
    if state == DONE {
        return result(cx, cx.undefined(), true);
    }
    cx.set_slot(helper, STATE, cx.int(RUNNING));
    let given = match cx.to_int32(cx.slot(helper, KIND)?)? {
        MAP => next_mapped(cx, helper),
        FILTER => next_kept(cx, helper),
        TAKE => next_taken(cx, helper),
        DROP => next_after_drop(cx, helper),
        FLAT_MAP => next_flat(cx, helper),
        _ => next_in_row(cx, helper),
    };
    match given {
        Ok(Some(value)) => {
            cx.set_slot(helper, STATE, cx.int(WAITING));
            result(cx, value, false)
        }
        Ok(None) => {
            end(cx, helper);
            result(cx, cx.undefined(), true)
        }
        Err(halt) => {
            end(cx, helper);
            Err(halt)
        }
    }
}

/// Closes what it reads from, the innermost first. A helper that has given nothing yet counts as done by then, and one
/// that waits as at work, which shows when closing calls it.
fn helper_return<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (helper, state) = helper_of(cx, &args, "return")?;
    let (source, inner) = (iteration_in(cx, helper, SOURCE)?, iteration_in(cx, helper, INNER)?);
    if state == WAITING {
        cx.set_slot(helper, STATE, cx.int(RUNNING));
    } else {
        end(cx, helper);
    }
    let mut closed = Ok(());
    if cx.is_object(inner.iterator) {
        closed = inner.finish(cx).map_err(|halt| source.close(cx, halt));
    }
    if closed.is_ok() && cx.is_object(source.iterator) {
        closed = source.finish(cx);
    }
    end(cx, helper);
    closed?;
    result(cx, cx.undefined(), true)
}

/// Calls the helper's function with `value` and how often it was called before. An error closes the iterator.
fn called<'a, S: Store>(each: &'a Scope<'_, S>, helper: Local, source: &Iteration, value: Local) -> Out<'a> {
    let count = each.to_number(each.slot(helper, COUNT)?)?;
    each.set_slot(helper, COUNT, each.number(count + 1.0));
    each.call(each.slot(helper, BY)?, each.undefined(), &[value, each.number(count)]).map_err(|halt| source.close(each, halt))
}

fn next_mapped<'s, S: Store>(cx: &'s Scope<'_, S>, helper: Local) -> Result<Option<Local<'s>>, Halt> {
    let source = iteration_in(cx, helper, SOURCE)?;
    match source.step(cx)? {
        Some(value) => called(cx, helper, &source, value).map(Some),
        None => Ok(None),
    }
}

fn next_kept<'s, S: Store>(cx: &'s Scope<'_, S>, helper: Local) -> Result<Option<Local<'s>>, Halt> {
    let source = iteration_in(cx, helper, SOURCE)?;
    let found = register(cx, helper)?;
    loop {
        let each = cx.child();
        let Some(value) = source.step(&each)? else { return Ok(None) };
        let answer = called(&each, helper, &source, value)?;
        if each.to_boolean(answer) {
            each.assign(found, value);
            return Ok(Some(found));
        }
    }
}

fn next_taken<'s, S: Store>(cx: &'s Scope<'_, S>, helper: Local) -> Result<Option<Local<'s>>, Halt> {
    let source = iteration_in(cx, helper, SOURCE)?;
    let left = cx.to_number(cx.slot(helper, BY)?)?;
    if left == 0.0 {
        // It counts as done before the iterator is closed.
        end(cx, helper);
        source.finish(cx)?;
        return Ok(None);
    }
    cx.set_slot(helper, BY, cx.number(left - 1.0));
    source.step(cx)
}

/// The values passed over are not read.
fn next_after_drop<'s, S: Store>(cx: &'s Scope<'_, S>, helper: Local) -> Result<Option<Local<'s>>, Halt> {
    let source = iteration_in(cx, helper, SOURCE)?;
    let mut left = cx.to_number(cx.slot(helper, BY)?)?;
    cx.set_slot(helper, BY, cx.int(0));
    while left > 0.0 {
        let each = cx.child();
        if source.advance(&each)?.is_none() {
            return Ok(None);
        }
        left -= 1.0;
    }
    source.step(cx)
}

fn next_flat<'s, S: Store>(cx: &'s Scope<'_, S>, helper: Local) -> Result<Option<Local<'s>>, Halt> {
    let source = iteration_in(cx, helper, SOURCE)?;
    let found = register(cx, helper)?;
    loop {
        let each = cx.child();
        let inner = iteration_in(&each, helper, INNER)?;
        if each.is_object(inner.iterator) {
            if let Some(value) = inner.step(&each).map_err(|halt| source.close(&each, halt))? {
                each.assign(found, value);
                return Ok(Some(found));
            }
            put_iteration(&each, helper, INNER, Iteration::of(each.undefined(), each.undefined()));
        } else {
            let Some(value) = source.step(&each)? else { return Ok(None) };
            let answer = called(&each, helper, &source, value)?;
            let inner = flattened(&each, answer, false, "Iterator.prototype.flatMap").map_err(|halt| source.close(&each, halt))?;
            put_iteration(&each, helper, INNER, inner);
        }
    }
}

/// `Iterator.concat`'s. Unlike everywhere else, an iterator that failed is closed: that is how Chrome does it.
fn next_in_row<'s, S: Store>(cx: &'s Scope<'_, S>, helper: Local) -> Result<Option<Local<'s>>, Halt> {
    let row = cx.slot(helper, BY)?;
    let found = register(cx, helper)?;
    loop {
        let each = cx.child();
        let source = iteration_in(&each, helper, SOURCE)?;
        if each.is_object(source.iterator) {
            if let Some(value) = source.step(&each).map_err(|halt| source.close(&each, halt))? {
                each.assign(found, value);
                return Ok(Some(found));
            }
            put_iteration(&each, helper, SOURCE, Iteration::of(each.undefined(), each.undefined()));
        } else {
            let place = each.to_uint32(each.slot(helper, COUNT)?)?;
            if place >= each.array_length(row) {
                return Ok(None);
            }
            each.set_slot(helper, COUNT, each.number(f64::from(place) + 2.0));
            let (value, method) = (each.get(row, Key::Index(place))?, each.get(row, Key::Index(place + 1))?);
            let iterator = each.call(method, value, &[])?;
            if !each.is_object(iterator) {
                return Err(complain(&each, "", iterator, " is not iterable"));
            }
            put_iteration(&each, helper, SOURCE, Iteration::direct(&each, iterator)?);
        }
    }
}

// ---- what `Iterator.from` puts around an iterator ----

fn wrapped_in<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, name: &str) -> Result<Iteration<'s>, Halt> {
    let this = args.this();
    if !cx.is_object(this) || cx.class(this) != Class::WrappedIterator {
        return Err(wrong_receiver(cx, this, &format!("%WrapForValidIteratorPrototype%.{name}")));
    }
    iteration_in(cx, this, 0)
}

/// What the iterator returns is passed on as it is.
fn wrapped_next<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let source = wrapped_in(cx, &args, "next")?;
    if !cx.is_callable(source.next) {
        return Err(wrong_value(cx, source.next, " is not a function"));
    }
    cx.call(source.next, source.iterator, &[])
}

fn wrapped_return<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let source = wrapped_in(cx, &args, "return")?;
    match method(cx, source.iterator, names::RETURN)? {
        Some(method) => cx.call(method, source.iterator, &[]),
        None => result(cx, cx.undefined(), true),
    }
}
