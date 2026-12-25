//! `Set`: what it does not share with `Map` (see `map.rs`).
use crate::iterator::Iteration;
use crate::map::{add, advance, charge_key, construct_with, finish, iterator, receiver, size_getter, species, visit, Collection, ENTRIES, KEYS};
use crate::{built, constructor, kept, link, members, Out};
use sg_vm::{names, Args, Attrs, Class, Cursor, Halt, Key, Local, Scope, Store};

const SET: Collection = Collection { name: "Set", class: Class::Set, iterator: Class::SetIterator, proto: kept::SET, adder: "add", pairs: false };

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.object()?;
    cx.keep(kept::SET, proto);
    let set = constructor(&cx, "Set", 0, construct::<S>, proto, &[])?;
    species(&cx, set)?;
    link(&cx, proto, set)?;
    let first = [
        built("has", 1, has::<S>),
        built("add", 1, append::<S>),
        built("delete", 1, delete::<S>),
        built("difference", 1, difference::<S>),
        built("clear", 0, clear::<S>),
        built("entries", 0, entries::<S>),
        built("forEach", 1, for_each::<S>),
        built("intersection", 1, intersection::<S>),
        built("isSubsetOf", 1, is_subset_of::<S>),
        built("isSupersetOf", 1, is_superset_of::<S>),
        built("isDisjointFrom", 1, is_disjoint_from::<S>),
    ];
    members(&cx, proto, &first)?;
    size_getter(&cx, proto, size::<S>)?;
    let rest = [
        built("symmetricDifference", 1, symmetric_difference::<S>),
        built("union", 1, union::<S>),
        built("values", 0, values::<S>),
    ];
    members(&cx, proto, &rest)?;
    // One function under two names, and the iterator.
    cx.define(proto, cx.key("keys")?, cx.get_named(proto, "values")?, Attrs::HIDDEN)?;
    finish(&cx, &SET, "values", next::<S>)
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    construct_with(cx, &args, &SET)
}

fn has<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let set = receiver(cx, &args, &SET, "Set.prototype.has")?;
    charge_key(cx, args.get(0))?;
    Ok(cx.boolean(cx.table_has(set, args.get(0))?))
}

fn append<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let set = receiver(cx, &args, &SET, "Set.prototype.add")?;
    add(cx, &SET, set, args.get(0), cx.undefined())?;
    Ok(set)
}

fn delete<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let set = receiver(cx, &args, &SET, "Set.prototype.delete")?;
    charge_key(cx, args.get(0))?;
    Ok(cx.boolean(cx.table_remove(set, args.get(0))?))
}

fn clear<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    cx.table_clear(receiver(cx, &args, &SET, "Set.prototype.clear")?);
    Ok(cx.undefined())
}

fn size<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let set = receiver(cx, &args, &SET, "get Set.prototype.size")?;
    Ok(cx.number(cx.table_len(set).into()))
}

fn for_each<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let set = receiver(cx, &args, &SET, "Set.prototype.forEach")?;
    visit(cx, &args, set)
}

fn entries<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    iterator(cx, &SET, receiver(cx, &args, &SET, "Set.prototype.entries")?, ENTRIES)
}

fn values<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    iterator(cx, &SET, receiver(cx, &args, &SET, "Set.prototype.values")?, KEYS)
}

fn next<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    advance(cx, &args, &SET)
}

// ---- with another set ----

/// The argument of these methods, as they look at it once at the start (`GetSetRecord`): anything with a size and the
/// methods `has` and `keys`.
struct Other<'s> {
    object: Local<'s>,
    /// An integer or infinity, not negative.
    size: f64,
    has: Local<'s>,
    keys: Local<'s>,
}

impl<'s> Other<'s> {
    fn has<S: Store>(&self, cx: &Scope<'_, S>, value: Local) -> Result<bool, Halt> {
        let scope = cx.child();
        let answer = scope.call(self.has, self.object, &[value])?;
        Ok(scope.to_boolean(answer))
    }

    /// The iterator `keys` gives. Unlike an iterable's it is not asked for through a symbol.
    fn keys<S: Store>(&self, cx: &'s Scope<'_, S>) -> Result<Iteration<'s>, Halt> {
        let iterator = cx.call(self.keys, self.object, &[])?;
        if !cx.is_object(iterator) {
            return Err(cx.type_error("Result of the keys method is not an object"));
        }
        let next = cx.get(iterator, names::NEXT)?;
        if !cx.is_callable(next) {
            return Err(not_a_function(cx, "next"));
        }
        Ok(Iteration::of(iterator, next))
    }
}

/// Chrome names the property and not what it holds.
fn not_a_function<S: Store>(cx: &Scope<'_, S>, property: &str) -> Halt {
    cx.type_error(&format!("string \"{property}\" is not a function"))
}

/// The set a method is called on, and its argument.
fn both<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, method: &str) -> Result<(Local<'s>, Other<'s>), Halt> {
    let set = receiver(cx, args, &SET, &format!("Set.prototype.{method}"))?;
    let object = args.get(0);
    if !cx.is_object(object) {
        return Err(cx.type_error(&format!("Set.prototype.{method} argument must be an object")));
    }
    let size = cx.to_number(cx.get_named(object, "size")?)?;
    if size.is_nan() {
        return Err(cx.type_error("The .size property is NaN"));
    }
    let size = size.trunc() + 0.0;
    if size < 0.0 {
        let text = cx.units(cx.to_string(cx.number(size))?);
        return Err(cx.range_error(&format!("'{}' is an invalid size", String::from_utf16_lossy(&text))));
    }
    let function = |name: &str| {
        let function = cx.get_named(object, name)?;
        if cx.is_callable(function) {
            Ok(function)
        } else {
            Err(not_a_function(cx, name))
        }
    };
    Ok((set, Other { object, size, has: function("has")?, keys: function("keys")? }))
}

/// A new set with the elements of `from`. No code of the program runs.
fn copy<'s, S: Store>(cx: &'s Scope<'_, S>, from: Option<Local>) -> Out<'s> {
    let set = cx.object_with(cx.at(kept::SET), Class::Set, 0)?;
    if let Some(from) = from {
        each_of(cx, from, |each, value| {
            add(each, &SET, set, value, each.undefined())?;
            Ok(true)
        })?;
    }
    Ok(set)
}

/// Gives `f` each element of `set`, also one that is added meanwhile, until it answers `false`. Whether it never did.
fn each_of<S: Store>(cx: &Scope<'_, S>, set: Local, mut f: impl FnMut(&Scope<'_, S>, Local) -> Result<bool, Halt>) -> Result<bool, Halt> {
    let mut at = Cursor::default();
    loop {
        let each = cx.child();
        each.charge(1)?;
        let Some((value, _, after)) = each.table_next(set, at)? else { return Ok(true) };
        at = after;
        if !f(&each, value)? {
            return Ok(false);
        }
    }
}

/// Gives `f` each value of the iterator until it answers `false`, and then closes the iterator. Whether it never did.
/// No `f` here runs the program's code; what it can throw is that there is no room, and then the iterator is not told.
fn each_from<S: Store>(cx: &Scope<'_, S>, keys: &Iteration, mut f: impl FnMut(&Scope<'_, S>, Local) -> Result<bool, Halt>) -> Result<bool, Halt> {
    loop {
        let each = cx.child();
        let Some(value) = keys.step(&each)? else { return Ok(true) };
        charge_key(&each, value)?;
        if !f(&each, value)? {
            keys.finish(&each)?;
            return Ok(false);
        }
    }
}

/// Whether the set is no larger than `size`: the smaller side is the one these methods go through.
fn holds<S: Store>(cx: &Scope<'_, S>, set: Local, size: f64) -> bool {
    f64::from(cx.table_len(set)) <= size
}

fn union<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (set, other) = both(cx, &args, "union")?;
    let keys = other.keys(cx)?;
    let result = copy(cx, Some(set))?;
    each_from(cx, &keys, |each, value| add(each, &SET, result, value, each.undefined()).map(|()| true))?;
    Ok(result)
}

fn intersection<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (set, other) = both(cx, &args, "intersection")?;
    if holds(cx, set, other.size) {
        let result = copy(cx, None)?;
        each_of(cx, set, |each, value| {
            if other.has(each, value)? {
                add(each, &SET, result, value, each.undefined())?;
            }
            Ok(true)
        })?;
        return Ok(result);
    }
    let keys = other.keys(cx)?;
    let result = copy(cx, None)?;
    each_from(cx, &keys, |each, value| {
        if each.table_has(set, value)? {
            add(each, &SET, result, value, each.undefined())?;
        }
        Ok(true)
    })?;
    Ok(result)
}

fn difference<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (set, other) = both(cx, &args, "difference")?;
    // As in V8 the copy is made before any more of the program's code runs, and is what is gone through: changes to
    // the set meanwhile do not count.
    let result = copy(cx, Some(set))?;
    if holds(cx, result, other.size) {
        each_of(cx, result, |each, value| {
            if other.has(each, value)? {
                each.table_remove(result, value)?;
            }
            Ok(true)
        })?;
        return Ok(result);
    }
    let keys = other.keys(cx)?;
    each_from(cx, &keys, |each, value| each.table_remove(result, value).map(|_| true))?;
    Ok(result)
}

fn symmetric_difference<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (set, other) = both(cx, &args, "symmetricDifference")?;
    let keys = other.keys(cx)?;
    let result = copy(cx, Some(set))?;
    each_from(cx, &keys, |each, value| {
        // The iterator may change the set as it goes, so it is asked each time.
        if each.table_has(set, value)? {
            each.table_remove(result, value)?;
        } else {
            add(each, &SET, result, value, each.undefined())?;
        }
        Ok(true)
    })?;
    Ok(result)
}

fn is_subset_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (set, other) = both(cx, &args, "isSubsetOf")?;
    let answer = holds(cx, set, other.size) && each_of(cx, set, |each, value| other.has(each, value))?;
    Ok(cx.boolean(answer))
}

fn is_superset_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (set, other) = both(cx, &args, "isSupersetOf")?;
    if f64::from(cx.table_len(set)) < other.size {
        return Ok(cx.boolean(false));
    }
    let keys = other.keys(cx)?;
    Ok(cx.boolean(each_from(cx, &keys, |each, value| each.table_has(set, value))?))
}

fn is_disjoint_from<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (set, other) = both(cx, &args, "isDisjointFrom")?;
    let answer = if holds(cx, set, other.size) {
        each_of(cx, set, |each, value| Ok(!other.has(each, value)?))?
    } else {
        let keys = other.keys(cx)?;
        each_from(cx, &keys, |each, value| Ok(!each.table_has(set, value)?))?
    };
    Ok(cx.boolean(answer))
}
