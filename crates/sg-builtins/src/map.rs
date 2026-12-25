//! `Map`, and what it shares with `Set`: both have a table of entries in the order they were added, which the store
//! keeps (`Store::table_put` and its neighbours), and iterators that walk it with a [`Cursor`].
use crate::iterator::{result, wrong_receiver, Iteration};
use crate::message::{complain, tell, wrong_value, Part};
use crate::string::text::{length, work};
use crate::{built, constructor, create_from, kept, link, members, Out};
use sg_vm::{names, Args, Attrs, Class, Cursor, ErrorKind, Halt, Key, Kind, Local, Put, Scope, Store};

/// `Map` or `Set`.
pub(crate) struct Collection {
    pub(crate) name: &'static str,
    pub(crate) class: Class,
    pub(crate) iterator: Class,
    /// The register of its prototype. The next one has its iterators' prototype.
    pub(crate) proto: usize,
    /// The method the constructor gives each element to, and whether an element is a key and a value.
    pub(crate) adder: &'static str,
    pub(crate) pairs: bool,
}

const MAP: Collection = Collection { name: "Map", class: Class::Map, iterator: Class::MapIterator, proto: kept::MAP, adder: "set", pairs: true };

/// What an iterator gives. A set's values are its keys.
pub(crate) const KEYS: i32 = 0;
const VALUES: i32 = 1;
pub(crate) const ENTRIES: i32 = 2;

// An iterator's internal slots.
const ITERATED: u8 = 0;
const NUMBER: u8 = 1;
const PLACE: u8 = 2;
const GIVES: u8 = 3;

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.object()?;
    cx.keep(kept::MAP, proto);
    let map = constructor(&cx, "Map", 0, construct::<S>, proto, &[built("groupBy", 2, group_by::<S>)])?;
    species(&cx, map)?;
    link(&cx, proto, map)?;
    let first = [
        built("get", 1, get::<S>),
        built("set", 2, set::<S>),
        built("has", 1, has::<S>),
        built("delete", 1, delete::<S>),
        built("clear", 0, clear::<S>),
        built("entries", 0, entries::<S>),
        built("forEach", 1, for_each::<S>),
        built("keys", 0, keys::<S>),
    ];
    members(&cx, proto, &first)?;
    size_getter(&cx, proto, size::<S>)?;
    let rest = [
        built("values", 0, values::<S>),
        built("getOrInsert", 2, get_or_insert::<S>),
        built("getOrInsertComputed", 2, get_or_insert_computed::<S>),
    ];
    members(&cx, proto, &rest)?;
    finish(&cx, &MAP, "entries", next::<S>)
}

/// What both prototypes end with: the tag, and one of the methods as the iterator. Then the iterators' prototype.
pub(crate) fn finish<S: Store>(cx: &Scope<'_, S>, of: &Collection, iterator: &str, next: sg_vm::NativeFn<S>) -> Result<(), Halt> {
    let proto = cx.at(of.proto);
    cx.define(proto, Key::TO_STRING_TAG, cx.string(of.name)?, Attrs::CONFIGURABLE)?;
    cx.define(proto, Key::ITERATOR, cx.get_named(proto, iterator)?, Attrs::HIDDEN)?;
    let iterators = cx.object_with(cx.at(kept::ITERATOR_PROTO), Class::Ordinary, 0)?;
    cx.keep(of.proto + 1, iterators);
    cx.method(iterators, "next", 0, next)?;
    cx.define(iterators, Key::TO_STRING_TAG, cx.string(&format!("{} Iterator", of.name))?, Attrs::CONFIGURABLE)
}

/// `get [Symbol.species]` of a constructor: `this`.
pub(crate) fn species<S: Store>(cx: &Scope<'_, S>, constructor: Local) -> Result<(), Halt> {
    fn itself<'s, S: Store>(_: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
        Ok(args.this())
    }
    let getter = cx.function("get [Symbol.species]", 0, itself::<S>)?;
    cx.define_accessor(constructor, Key::SPECIES, getter, cx.undefined(), Attrs::CONFIGURABLE)
}

pub(crate) fn size_getter<S: Store>(cx: &Scope<'_, S>, proto: Local, size: sg_vm::NativeFn<S>) -> Result<(), Halt> {
    let getter = cx.function("get size", 0, size)?;
    cx.define_accessor(proto, cx.key("size")?, getter, cx.undefined(), Attrs::CONFIGURABLE)
}

// ---- both ----

/// `this`, which must be one of `of`. `method` is the name an error gives it.
pub(crate) fn receiver<'s, S: Store>(cx: &Scope<'_, S>, args: &Args<'s>, of: &Collection, method: &str) -> Out<'s> {
    let this = args.this();
    if !cx.is_object(this) || cx.class(this) != of.class {
        return Err(wrong_receiver(cx, this, method));
    }
    Ok(this)
}

/// Spends what comparing a key costs before it is looked up: the whole of a string may be read.
pub(crate) fn charge_key<S: Store>(cx: &Scope<'_, S>, key: Local) -> Result<(), Halt> {
    if cx.is_string(key) {
        cx.charge(work(length(cx, key)))?;
    }
    Ok(())
}

/// Stores an entry, or throws because there are too many.
pub(crate) fn add<S: Store>(cx: &Scope<'_, S>, of: &Collection, table: Local, key: Local, value: Local) -> Result<(), Halt> {
    charge_key(cx, key)?;
    match cx.table_put(table, key, value)? {
        Put::Done => Ok(()),
        Put::Full => Err(cx.range_error(&format!("{} maximum size exceeded", of.name))),
    }
}

/// `new Map(iterable)` and `new Set(iterable)`.
pub(crate) fn construct_with<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, of: &Collection) -> Out<'s> {
    if args.new_target().is_none() {
        return Err(cx.type_error(&format!("Constructor {} requires 'new'", of.name)));
    }
    let made = create_from(cx, args, of.proto, of.class, 0)?;
    fill(cx, made, args.get(0), of.adder, of.pairs)
}

/// Gives each element of `items`, if there are any, to `made`'s method `adder`, an entry as its key and value, and
/// returns `made`.
pub(crate) fn fill<'s, S: Store>(cx: &'s Scope<'_, S>, made: Local<'s>, items: Local, adder: &str, pairs: bool) -> Out<'s> {
    if cx.is_nullish(items) {
        return Ok(made);
    }
    let property = adder;
    let adder = cx.get_named(made, property)?;
    if !cx.is_callable(adder) {
        let property = format!("' returned for property '{property}' of object '");
        let parts = [Part::Text("'"), Part::Value(adder), Part::Text(&property), Part::Value(made), Part::Text("' is not a function")];
        return Err(tell(cx, ErrorKind::Type, &parts));
    }
    let items = Iteration::open(cx, items)?;
    loop {
        let each = cx.child();
        let Some(item) = items.step(&each)? else { return Ok(made) };
        let give = || {
            if !pairs {
                return each.call(adder, made, &[item]);
            }
            if !each.is_object(item) {
                return Err(complain(&each, "Iterator value ", item, " is not an entry object"));
            }
            let key = each.get(item, Key::Index(0))?;
            let value = each.get(item, Key::Index(1))?;
            each.call(adder, made, &[key, value])
        };
        if let Err(halt) = give() {
            return Err(items.close(&each, halt));
        }
    }
}

/// `forEach`: an entry added meanwhile is visited, one deleted before its turn is not.
pub(crate) fn visit<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, table: Local) -> Out<'s> {
    let callback = args.get(0);
    if !cx.is_callable(callback) {
        return Err(wrong_value(cx, callback, " is not a function"));
    }
    let set = cx.class(table) == Class::Set;
    let mut at = Cursor::default();
    loop {
        let each = cx.child();
        each.charge(1)?;
        let Some((key, value, after)) = each.table_next(table, at)? else { return Ok(cx.undefined()) };
        at = after;
        each.call(callback, args.get(1), &[if set { key } else { value }, key, table])?;
    }
}

pub(crate) fn iterator<'s, S: Store>(cx: &'s Scope<'_, S>, of: &Collection, table: Local, gives: i32) -> Out<'s> {
    let iterator = cx.object_with(cx.at(of.proto + 1), of.iterator, 4)?;
    cx.set_slot(iterator, ITERATED, table);
    store_cursor(cx, iterator, Cursor::default());
    cx.set_slot(iterator, GIVES, cx.int(gives));
    Ok(iterator)
}

/// An entry's number is below 2^53, as many as a program can ever add: a number of the program's holds it exactly.
fn store_cursor<S: Store>(cx: &Scope<'_, S>, iterator: Local, at: Cursor) {
    cx.set_slot(iterator, NUMBER, cx.number(at.number as f64));
    cx.set_slot(iterator, PLACE, cx.number(at.place.into()));
}

/// The `next` of both kinds of iterator. One that has said it is done stays so, whatever is added later.
pub(crate) fn advance<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, of: &Collection) -> Out<'s> {
    let this = args.this();
    if !cx.is_object(this) || cx.class(this) != of.iterator {
        return Err(wrong_receiver(cx, this, &format!("{} Iterator.prototype.next", of.name)));
    }
    let table = cx.slot(this, ITERATED)?;
    if cx.is_undefined(table) {
        return result(cx, cx.undefined(), true);
    }
    let at = Cursor { number: cx.to_number(cx.slot(this, NUMBER)?)? as u64, place: cx.to_uint32(cx.slot(this, PLACE)?)? };
    let Some((key, value, after)) = cx.table_next(table, at)? else {
        cx.set_slot(this, ITERATED, cx.undefined());
        return result(cx, cx.undefined(), true);
    };
    store_cursor(cx, this, after);
    let given = match cx.to_int32(cx.slot(this, GIVES)?)? {
        KEYS => key,
        VALUES => value,
        _ => cx.array_of(&[key, if of.class == Class::Set { key } else { value }])?,
    };
    result(cx, given, false)
}

// ---- Map ----

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    construct_with(cx, &args, &MAP)
}

fn get<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let map = receiver(cx, &args, &MAP, "Map.prototype.get")?;
    charge_key(cx, args.get(0))?;
    Ok(cx.table_get(map, args.get(0))?.unwrap_or_else(|| cx.undefined()))
}

fn set<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let map = receiver(cx, &args, &MAP, "Map.prototype.set")?;
    add(cx, &MAP, map, args.get(0), args.get(1))?;
    Ok(map)
}

fn has<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let map = receiver(cx, &args, &MAP, "Map.prototype.has")?;
    charge_key(cx, args.get(0))?;
    Ok(cx.boolean(cx.table_has(map, args.get(0))?))
}

fn delete<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let map = receiver(cx, &args, &MAP, "Map.prototype.delete")?;
    charge_key(cx, args.get(0))?;
    Ok(cx.boolean(cx.table_remove(map, args.get(0))?))
}

fn clear<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    cx.table_clear(receiver(cx, &args, &MAP, "Map.prototype.clear")?);
    Ok(cx.undefined())
}

fn size<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let map = receiver(cx, &args, &MAP, "get Map.prototype.size")?;
    Ok(cx.number(cx.table_len(map).into()))
}

fn for_each<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let map = receiver(cx, &args, &MAP, "Map.prototype.forEach")?;
    visit(cx, &args, map)
}

fn entries<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    iterator(cx, &MAP, receiver(cx, &args, &MAP, "Map.prototype.entries")?, ENTRIES)
}

fn keys<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    iterator(cx, &MAP, receiver(cx, &args, &MAP, "Map.prototype.keys")?, KEYS)
}

fn values<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    iterator(cx, &MAP, receiver(cx, &args, &MAP, "Map.prototype.values")?, VALUES)
}

fn next<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    advance(cx, &args, &MAP)
}

fn get_or_insert<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let map = receiver(cx, &args, &MAP, "Map.prototype.getOrInsert")?;
    charge_key(cx, args.get(0))?;
    if let Some(value) = cx.table_get(map, args.get(0))? {
        return Ok(value);
    }
    add(cx, &MAP, map, args.get(0), args.get(1))?;
    Ok(args.get(1))
}

fn get_or_insert_computed<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let map = receiver(cx, &args, &MAP, "Map.prototype.getOrInsertComputed")?;
    let (mut key, callback) = (args.get(0), args.get(1));
    if !cx.is_callable(callback) {
        // Chrome names the method, not what it was given.
        return Err(cx.type_error("Map.prototype.getOrInsertComputed is not a function"));
    }
    charge_key(cx, key)?;
    if let Some(value) = cx.table_get(map, key)? {
        return Ok(value);
    }
    if matches!(cx.kind(key), Kind::Double) && cx.to_number(key)? == 0.0 {
        // The callback is given the key as the map keeps it.
        key = cx.int(0);
    }
    let value = cx.call(callback, cx.undefined(), &[key])?;
    // The callback may have changed the map, this entry included: the key is looked up anew.
    add(cx, &MAP, map, key, value)?;
    Ok(value)
}

/// `Map.groupBy`.
fn group_by<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (items, callback) = (args.get(0), args.get(1));
    if cx.is_nullish(items) {
        return Err(cx.type_error("Map.groupBy called on null or undefined"));
    }
    if !cx.is_callable(callback) {
        return Err(complain(cx, "", callback, " is not a function"));
    }
    // The program cannot reach the map before the end, so it is filled as the elements come.
    let groups = cx.object_with(cx.at(kept::MAP), Class::Map, 0)?;
    let items = Iteration::open(cx, items)?;
    let mut k = 0.0;
    loop {
        let each = cx.child();
        let Some(item) = items.step(&each)? else { return Ok(groups) };
        let sort = || {
            let key = each.call(callback, each.undefined(), &[item, each.number(k)])?;
            charge_key(&each, key)?;
            let group = match each.table_get(groups, key)? {
                Some(group) => group,
                None => {
                    let group = each.array()?;
                    add(&each, &MAP, groups, key, group)?;
                    group
                }
            };
            each.define(group, Key::Index(each.array_length(group)), item, Attrs::DATA)
        };
        if let Err(halt) = sort() {
            return Err(items.close(&each, halt));
        }
        k += 1.0;
    }
}
