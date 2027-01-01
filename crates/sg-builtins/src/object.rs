//! `Object` and `Object.prototype`.
use crate::iterator::Iteration;
use crate::message::{complain, complain_after, key_text, nearest_in, refuse, register, unworded, wrong_value};
use crate::{built, constructor, create_from, is_absent, kept, link, members, Out};
use sg_vm::{
    intrinsic, names, Args, Attrs, Class, ErrorKind, Halt, Key, Kind, Local, Property, Refusal, Scope, Store, Word, DESCRIPTOR_FIELDS,
};

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.at(intrinsic::OBJECT_PROTO);
    let statics = [
        built("assign", 2, assign::<S>),
        built("getOwnPropertyDescriptor", 2, get_own_property_descriptor::<S>),
        built("getOwnPropertyDescriptors", 1, get_own_property_descriptors::<S>),
        built("getOwnPropertyNames", 1, get_own_property_names::<S>),
        built("getOwnPropertySymbols", 1, get_own_property_symbols::<S>),
        built("hasOwn", 2, has_own::<S>),
        built("is", 2, is::<S>),
        built("preventExtensions", 1, prevent_extensions::<S>),
        built("seal", 1, seal::<S>),
        built("create", 2, create::<S>),
        built("defineProperties", 2, define_properties::<S>),
        built("defineProperty", 3, define_property::<S>),
        built("freeze", 1, freeze::<S>),
        built("getPrototypeOf", 1, get_prototype_of::<S>),
        built("setPrototypeOf", 2, set_prototype_of::<S>),
        built("isExtensible", 1, is_extensible::<S>),
        built("isFrozen", 1, is_frozen::<S>),
        built("isSealed", 1, is_sealed::<S>),
        built("keys", 1, keys::<S>),
        built("entries", 1, entries::<S>),
        built("fromEntries", 1, from_entries::<S>),
        built("values", 1, values::<S>),
        built("groupBy", 2, group_by::<S>),
    ];
    let object = constructor(&cx, "Object", 1, construct::<S>, proto, &statics)?;
    cx.keep(kept::OBJECT, object);
    link(&cx, proto, object)?;
    let on_prototype = [
        built("__defineGetter__", 2, define_getter::<S>),
        built("__defineSetter__", 2, define_setter::<S>),
        built("hasOwnProperty", 1, has_own_property::<S>),
        built("__lookupGetter__", 1, lookup_getter::<S>),
        built("__lookupSetter__", 1, lookup_setter::<S>),
        built("isPrototypeOf", 1, is_prototype_of::<S>),
        built("propertyIsEnumerable", 1, property_is_enumerable::<S>),
        built("toString", 0, to_string::<S>),
        built("valueOf", 0, value_of::<S>),
    ];
    members(&cx, proto, &on_prototype)?;
    let getter = cx.function("get __proto__", 0, proto_getter::<S>)?;
    let setter = cx.function("set __proto__", 1, proto_setter::<S>)?;
    cx.define_accessor(proto, names::PROTO, getter, setter, Attrs::CONFIGURABLE)?;
    members(&cx, proto, &[built("toLocaleString", 0, to_locale_string::<S>)])?;
    let to_string = cx.get(proto, names::TO_STRING)?;
    cx.keep(kept::OBJECT_TO_STRING, to_string);
    Ok(())
}

/// `Object(value)`, with or without `new`.
fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    // Constructed for a class that extends `Object`: the class's own kind of object, whatever the argument.
    if let Some(target) = args.new_target() {
        if !cx.same_value(target, args.callee())? {
            return create_from(cx, &args, intrinsic::OBJECT_PROTO, Class::Ordinary, 0);
        }
    }
    let value = args.get(0);
    if cx.is_nullish(value) {
        return cx.object();
    }
    cx.to_object(value)
}

/// A value that is to be a prototype: an object or `null`.
pub(crate) fn prototype_argument<'s, S: Store>(cx: &Scope<'_, S>, value: Local<'s>) -> Out<'s> {
    if cx.is_object(value) || cx.kind(value) == Kind::Null {
        Ok(value)
    } else {
        Err(complain(cx, "Object prototype may only be an Object or null: ", value, ""))
    }
}

/// Exact Chrome 148 wording for a proxy trap that returned falsish.
fn trap_falsish<S: Store>(cx: &Scope<'_, S>, trap: &str, key: Option<Key>) -> Halt {
    match (trap, key) {
        ("preventExtensions", _) => cx.type_error("'preventExtensions' on proxy: trap returned falsish"),
        ("setPrototypeOf", _) => cx.type_error("'setPrototypeOf' on proxy: trap returned falsish for property 'undefined'"),
        (trap, Some(k)) => about_key(cx, &format!("'{trap}' on proxy: trap returned falsish for property '"), k, "'"),
        (trap, None) => cx.type_error(&format!("'{trap}' on proxy: trap returned falsish")),
    }
}

/// `[[SetPrototypeOf]]`. `Object.prototype` keeps the prototype it has (enforced in `sg-vm` so proxies respect it too).
pub(crate) fn set_prototype<S: Store>(cx: &Scope<'_, S>, object: Local, proto: Local) -> Result<bool, Halt> {
    cx.set_proto(object, proto)
}

/// As [`set_prototype`], for what throws when the object refuses.
fn set_prototype_or_throw<S: Store>(cx: &Scope<'_, S>, object: Local, proto: Local) -> Result<(), Halt> {
    if set_prototype(cx, object, proto)? {
        return Ok(());
    }
    Err(match cx.take_refusal() {
        Some(Refusal::TrapFalsish { trap, key }) => trap_falsish(cx, trap, key),
        Some(Refusal::ImmutablePrototype) => cx.type_error("Immutable prototype object 'Object.prototype' cannot have their prototype set"),
        Some(Refusal::CyclicPrototype) => cx.type_error("Cyclic __proto__ value"),
        Some(Refusal::NotExtensible) => complain(cx, "", object, " is not extensible"),
        _ if cx.same(object, cx.at(intrinsic::OBJECT_PROTO)) => cx.type_error("Immutable prototype object 'Object.prototype' cannot have their prototype set"),
        _ if cx.class(object) != Class::Proxy && cx.is_extensible(object)? => cx.type_error("Cyclic __proto__ value"),
        _ => complain(cx, "", object, " is not extensible"),
    })
}

/// `ToPropertyDescriptor`.
pub(crate) fn to_descriptor<'s, S: Store>(cx: &'s Scope<'_, S>, object: Local<'s>) -> Result<Property<'s>, Halt> {
    if !cx.is_object(object) {
        return Err(complain(cx, "Property description must be an object: ", object, ""));
    }
    let store = cx.store();
    let ordinary = cx.class(object) == Class::Ordinary;
    let plain = cx.descriptor_fields(object)?;
    let field = |key: Key| -> Result<Option<Local<'s>>, Halt> {
        if let Some(fields) = &plain {
            return Ok(DESCRIPTOR_FIELDS.iter().position(|&field| field == key).and_then(|place| fields[place]));
        }
        if ordinary {
            let o = cx.peek(object);
            if let Some((attrs, val, _)) = cx.own(object, key)? {
                if !attrs.accessor() {
                    return Ok(Some(val));
                }
            } else {
                let proto = store.proto(o);
                if proto.is_nullish()
                    || (proto.bits() == cx.peek(cx.at(intrinsic::OBJECT_PROTO)).bits()
                        && store.proto(proto).is_nullish()
                        && store.own(proto, key).is_none())
                {
                    return Ok(None);
                }
            }
        }
        if cx.has(object, key)? {
            Ok(Some(cx.get(object, key)?))
        } else {
            Ok(None)
        }
    };
    let flag = |key: Key| -> Result<Option<bool>, Halt> { Ok(field(key)?.map(|v| cx.to_boolean(v))) };
    let enumerable = flag(names::ENUMERABLE)?;
    let configurable = flag(names::CONFIGURABLE)?;
    let value = field(names::VALUE)?;
    let writable = flag(names::WRITABLE)?;
    let getter = field(names::GET)?;
    if let Some(g) = getter {
        if !cx.is_undefined(g) && !cx.is_callable(g) {
            return Err(complain(cx, "Getter must be a function: ", g, ""));
        }
    }
    let setter = field(names::SET)?;
    if let Some(s) = setter {
        if !cx.is_undefined(s) && !cx.is_callable(s) {
            return Err(complain(cx, "Setter must be a function: ", s, ""));
        }
    }
    if (getter.is_some() || setter.is_some()) && (value.is_some() || writable.is_some()) {
        return Err(complain(cx, "Invalid property descriptor. Cannot both specify accessors and a value or writable attribute, ", object, ""));
    }
    Ok(Property { value, getter, setter, writable, enumerable, configurable })
}

/// `FromPropertyDescriptor`, of a property that exists.
pub(crate) fn from_descriptor<'s, S: Store>(cx: &'s Scope<'_, S>, (attrs, value, setter): (Attrs, Local, Local)) -> Out<'s> {
    let d = cx.object()?;
    if attrs.accessor() && cx.same(value, cx.at(sg_vm::intrinsic::NOT_BUILT)) {
        return Err(Halt::Unsupported("the descriptor of a built-in that is not there yet"));
    }
    if attrs.accessor() {
        cx.define(d, names::GET, value, Attrs::DATA)?;
        cx.define(d, names::SET, setter, Attrs::DATA)?;
    } else {
        cx.define(d, names::VALUE, value, Attrs::DATA)?;
        cx.define(d, names::WRITABLE, cx.boolean(attrs.writable()), Attrs::DATA)?;
    }
    cx.define(d, names::ENUMERABLE, cx.boolean(attrs.enumerable()), Attrs::DATA)?;
    cx.define(d, names::CONFIGURABLE, cx.boolean(attrs.configurable()), Attrs::DATA)?;
    Ok(d)
}

/// `DefinePropertyOrThrow`.
fn define_or_throw<S: Store>(cx: &Scope<'_, S>, object: Local, key: Key, property: &Property) -> Result<(), Halt> {
    // The fields a descriptor leaves out are taken from the property that is there, and the real one is not.
    if is_absent(cx, object, key)? {
        return Err(Halt::Unsupported("redefining a built-in that is not there yet"));
    }
    let length_was_writable = cx.class(object) != Class::Proxy && is_length(cx, object, key)? && is_writable(cx, object, key)?;
    if cx.define_own(object, key, property)? {
        return Ok(());
    }
    let refusal = cx.take_refusal();
    if length_was_writable && property.getter.is_none() && property.setter.is_none() && property.enumerable != Some(true) && property.configurable != Some(true) {
        // All that is left to refuse is an element that cannot go, or a `length` that converting the new one made
        // read-only. Where the call itself asked for read-only the two look the same afterwards.
        if is_writable(cx, object, key)? || (property.writable == Some(false) && !property.value.is_some_and(|v| cx.is_object(v))) {
            return Err(element_stays(cx, "", object));
        }
        if property.writable == Some(false) {
            return Err(unworded(cx, ErrorKind::Type, "Cannot redefine property: length"));
        }
    }
    Err(match refusal {
        Some(Refusal::TrapFalsish { trap, key: k }) => trap_falsish(cx, trap, k),
        Some(Refusal::CannotRedefine(k)) => about_key(cx, "Cannot redefine property: ", k, ""),
        Some(Refusal::CannotDefine(k)) => about_key(cx, "Cannot define property ", k, ", object is not extensible"),
        Some(Refusal::InvalidTypedIndex) => cx.type_error("Invalid typed array index"),
        _ if cx.class(object) != Class::Proxy && cx.has_own(object, key)? => about_key(cx, "Cannot redefine property: ", key, ""),
        _ if cx.is_element_key(object, key) => cx.type_error("Invalid typed array index"),
        _ => about_key(cx, "Cannot define property ", key, ", object is not extensible"),
    })
}

pub(crate) fn is_length<S: Store>(cx: &Scope<'_, S>, object: Local, key: Key) -> Result<bool, Halt> {
    Ok(key == names::LENGTH && cx.is_array(object)?)
}

pub(crate) fn is_writable<S: Store>(cx: &Scope<'_, S>, object: Local, key: Key) -> Result<bool, Halt> {
    let scope = cx.child();
    Ok(matches!(scope.own(object, key)?, Some((attrs, ..)) if attrs.writable()))
}

/// Throws the `TypeError` for a property that would not change: `key` between `before` and `after`.
pub(crate) fn about_key<S: Store>(cx: &Scope<'_, S>, before: &str, key: Key, after: &str) -> Halt {
    let mut text: Vec<u16> = before.encode_utf16().collect();
    match key_text(cx, key) {
        Ok(units) => text.extend(units),
        Err(halt) => return halt,
    }
    text.extend(after.encode_utf16());
    refuse(cx, ErrorKind::Type, &text)
}

/// Throws the `TypeError` for an array that could not be made as short as asked: its last element cannot be deleted.
fn element_stays<S: Store>(cx: &Scope<'_, S>, before: &str, array: Local) -> Halt {
    let last = cx.array_length(array).saturating_sub(1);
    complain(cx, &format!("{before}Cannot delete property '{last}' of "), array, "")
}

/// Throws the `TypeError` for an assignment to `object` that came to nothing, as V8 words it: by what stands in the
/// way, found again without running the program's code. `length` says that the assignment was to the `length` of an
/// array, which could be written until then.
pub(crate) fn refused_assignment<S: Store>(cx: &Scope<'_, S>, object: Local, key: Key, length: bool) -> Halt {
    if let Some(refusal) = cx.take_refusal() {
        match refusal {
            Refusal::TrapFalsish { trap, key: k } => return trap_falsish(cx, trap, k),
            Refusal::CannotDefine(k) => return about_key(cx, "Cannot define property ", k, ", object is not extensible"),
            Refusal::CannotRedefine(k) => return about_key(cx, "Cannot redefine property: ", k, ""),
            _ => {}
        }
    }
    let why = || -> Result<Halt, Halt> {
        let target = if cx.class(object) == Class::Proxy { cx.unwrap_proxy(object)? } else { object };
        if !cx.is_object(target) {
            return Ok(about_key(cx, "Cannot add property ", key, ", object is not extensible"));
        }
        let of_length = if length { "Failed to set the 'length' property on 'Array': " } else { "" };
        let read_only = |key: Key| -> Result<Halt, Halt> {
            let mut before: Vec<u16> = of_length.encode_utf16().chain("Cannot assign to read only property '".encode_utf16()).collect();
            before.extend(key_text(cx, key)?);
            before.extend(format!("' of {} '", cx.type_of(object)).encode_utf16());
            Ok(complain_after(cx, &before, object, "'"))
        };
        let holder = register(cx, target)?;
        let found = nearest_in(cx, holder, key)?;
        match found {
            Some(attrs) if attrs.accessor() => {
                let mut before: Vec<u16> = "Cannot set property ".encode_utf16().collect();
                before.extend(key_text(cx, key)?);
                before.extend(" of ".encode_utf16());
                Ok(complain_after(cx, &before, holder, " which has only a getter"))
            }
            Some(attrs) if !attrs.writable() => read_only(key),
            Some(_) if length => Ok(element_stays(cx, of_length, target)),
            _ if cx.is_extensible(target)? && cx.is_array(target)? => read_only(names::LENGTH),
            _ => Ok(about_key(cx, "Cannot add property ", key, ", object is not extensible")),
        }
    };
    why().unwrap_or_else(|halt| halt)
}

/// `ObjectDefineProperties`: every descriptor is read before any property is defined.
fn define_all<'s, S: Store>(cx: &'s Scope<'_, S>, object: Local, properties: Local<'s>) -> Result<(), Halt> {
    let properties = cx.to_object(properties)?;
    let mut descriptors = Vec::new();
    for key in cx.own_keys(properties)? {
        cx.charge(1)?;
        let Some((attrs, ..)) = cx.own(properties, key)? else { continue };
        if attrs.enumerable() {
            let d = cx.get(properties, key)?;
            descriptors.push((key, to_descriptor(cx, d)?));
        }
    }
    for (key, d) in &descriptors {
        define_or_throw(cx, object, *key, d)?;
    }
    Ok(())
}

fn assign<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let to = cx.to_object(args.get(0))?;
    for i in 1..args.len() {
        let source = args.get(i);
        if cx.is_nullish(source) {
            continue;
        }
        let scope = cx.child();
        let from = scope.to_object(source)?;
        let listing = scope.listing(from, sg_vm::Listed::Copy);
        let keys = match &listing {
            Some(listing) => listing.keys().collect(),
            None => scope.own_keys(from)?,
        };
        for (place, key) in keys.into_iter().enumerate() {
            let each = scope.child();
            each.charge(1)?;
            // A setter of `to` may have changed `from` since it was listed: then it is asked, as one is that cannot be.
            let listed = match &listing {
                Some(listing) => each.listed(from, listing, place)?,
                None => None,
            };
            let v = match listed {
                Some(v) => v,
                None => match each.own(from, key)? {
                    Some((attrs, value, _)) if attrs.enumerable() => own_value(&each, from, key, attrs, value)?,
                    _ => continue,
                },
            };
            let length = is_length(&each, to, key)? && is_writable(&each, to, key)?;
            if !each.set_as(to, key, v, to)? {
                return Err(refused_assignment(&each, to, key, length));
            }
        }
    }
    Ok(to)
}

fn create<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let proto = prototype_argument(cx, args.get(0))?;
    let object = cx.object_with(proto, Class::Ordinary, 0)?;
    if !cx.is_undefined(args.get(1)) {
        define_all(cx, object, args.get(1))?;
    }
    Ok(object)
}

fn define_properties<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = args.get(0);
    if !cx.is_object(object) {
        return Err(cx.type_error("Object.defineProperties called on non-object"));
    }
    define_all(cx, object, args.get(1))?;
    Ok(object)
}

fn define_property<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = args.get(0);
    if !cx.is_object(object) {
        return Err(cx.type_error("Object.defineProperty called on non-object"));
    }
    let key = cx.to_key(args.get(1))?;
    let d = to_descriptor(cx, args.get(2))?;
    define_or_throw(cx, object, key, &d)?;
    Ok(object)
}

#[derive(Clone, Copy)]
enum Listed {
    Keys,
    Values,
    Entries,
}

/// `[[Get]]` of a property that [`Scope::own`] just gave: its value, which nothing can have changed since, or what
/// its getter or proxy `get` trap answers.
fn own_value<'s, S: Store>(cx: &'s Scope<'_, S>, object: Local, key: Key, attrs: Attrs, value: Local<'s>) -> Out<'s> {
    if attrs.accessor() || cx.class(object) == Class::Proxy {
        cx.get(object, key)
    } else {
        Ok(value)
    }
}

/// `EnumerableOwnProperties`.
fn enumerable_own<'s, S: Store>(cx: &'s Scope<'_, S>, value: Local<'s>, listed: Listed) -> Out<'s> {
    let object = cx.to_object(value)?;
    let (names, values) = (sg_vm::Listed::Names, sg_vm::Listed::Values);
    match listed {
        Listed::Keys => {
            if let Some(listing) = cx.listing(object, names) {
                return cx.array_of_names(&listing);
            }
        }
        Listed::Values => {
            if let Some(listing) = cx.listing(object, values) {
                return cx.array_of_values(object, &listing);
            }
        }
        Listed::Entries => {}
    }
    let keys = cx.own_keys(object)?;
    let out = cx.array()?;
    let mut n = 0;
    for key in keys {
        if matches!(key, Key::Symbol(_)) {
            continue;
        }
        let each = cx.child();
        each.charge(1)?;
        let Some((attrs, value, _)) = each.own(object, key)? else { continue };
        if !attrs.enumerable() {
            continue;
        }
        let item = match listed {
            Listed::Keys => each.key_value(key)?,
            Listed::Values => own_value(&each, object, key, attrs, value)?,
            Listed::Entries => {
                let name = each.key_value(key)?;
                let v = own_value(&each, object, key, attrs, value)?;
                each.array_of(&[name, v])?
            }
        };
        each.define(out, Key::Index(n), item, Attrs::DATA)?;
        n += 1;
    }
    Ok(out)
}

fn entries<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    enumerable_own(cx, args.get(0), Listed::Entries)
}

/// `Object.fromEntries`. V8 closes the iterator here whatever goes wrong, also when it is the iterator that failed;
/// its other functions leave an iterator that failed alone.
fn from_entries<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if cx.is_nullish(args.get(0)) {
        return Err(cx.type_error("undefined is not iterable"));
    }
    let entries = Iteration::open(cx, args.get(0))?;
    let object = cx.object()?;
    loop {
        let each = cx.child();
        let add = || -> Result<bool, Halt> {
            let Some(entry) = entries.step(&each)? else { return Ok(false) };
            if !each.is_object(entry) {
                return Err(complain(&each, "Iterator value ", entry, " is not an entry object"));
            }
            let (name, value) = (each.get(entry, Key::Index(0))?, each.get(entry, Key::Index(1))?);
            each.create(object, each.to_key(name)?, value)
        };
        match add() {
            Ok(true) => {}
            Ok(false) => return Ok(object),
            Err(halt) => return Err(entries.close(&each, halt)),
        }
    }
}

/// `Object.groupBy`.
fn group_by<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (items, callback) = (args.get(0), args.get(1));
    if cx.is_nullish(items) {
        return Err(cx.type_error("Object.groupBy called on null or undefined"));
    }
    if !cx.is_callable(callback) {
        return Err(complain(cx, "", callback, " is not a function"));
    }
    // The groups in the order their first element came. The program cannot reach the object before the end, so it
    // is filled as the elements come.
    let groups = cx.object_with(cx.null(), Class::Ordinary, 0)?;
    let items = Iteration::open(cx, items)?;
    let mut k = 0.0;
    loop {
        let each = cx.child();
        let Some(item) = items.step(&each)? else { return Ok(groups) };
        let add = || {
            let name = each.call(callback, each.undefined(), &[item, each.number(k)])?;
            let key = each.to_key(name)?;
            let group = match each.own(groups, key)? {
                Some((_, group, _)) => group,
                None => {
                    let group = each.array()?;
                    each.define(groups, key, group, Attrs::DATA)?;
                    group
                }
            };
            each.define(group, Key::Index(each.array_length(group)), item, Attrs::DATA)
        };
        if let Err(halt) = add() {
            return Err(items.close(&each, halt));
        }
        k += 1.0;
    }
}

fn keys<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    enumerable_own(cx, args.get(0), Listed::Keys)
}

fn values<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    enumerable_own(cx, args.get(0), Listed::Values)
}

/// `SetIntegrityLevel`.
fn set_integrity<S: Store>(cx: &Scope<'_, S>, object: Local, frozen: bool) -> Result<(), Halt> {
    if !cx.prevent_extensions(object)? {
        if let Some(Refusal::TrapFalsish { trap, key }) = cx.take_refusal() {
            return Err(trap_falsish(cx, trap, key));
        }
        return Err(cx.type_error(if frozen { "Cannot freeze" } else { "Cannot seal" }));
    }
    // Chrome refuses to seal a module's namespace where it refuses to freeze it.
    let frozen = frozen || cx.class(object) == Class::Namespace;
    for key in cx.own_keys(object)? {
        // Elements can be neither. V8 does the rest first, and then says so.
        if cx.is_element_key(object, key) {
            continue;
        }
        let each = cx.child();
        each.charge(1)?;
        let mut d = Property { configurable: Some(false), ..Property::default() };
        if frozen {
            let Some((attrs, ..)) = each.own(object, key)? else { continue };
            if !attrs.accessor() {
                d.writable = Some(false);
            }
        }
        define_or_throw(&each, object, key, &d)?;
    }
    if cx.class(object).element_size().is_some() && cx.view(object).is_some_and(|view| view.length > 0) {
        let what = if frozen { "freeze" } else { "seal" };
        return Err(cx.type_error(&format!("Cannot {what} array buffer views with elements")));
    }
    Ok(())
}

/// `TestIntegrityLevel`.
fn test_integrity<S: Store>(cx: &Scope<'_, S>, object: Local, frozen: bool) -> Result<bool, Halt> {
    if cx.is_extensible(object)? {
        return Ok(false);
    }
    let array = cx.is_array(object)?;
    // V8 goes by the length a typed array was made with, also when its buffer is detached, and asks only whether it is
    // frozen: one that is not extensible counts as sealed, though its elements are configurable.
    if frozen && cx.class(object).element_size().is_some() && cx.to_number(cx.slot(object, sg_vm::typed::slots::LENGTH)?)? > 0.0 {
        return Ok(false);
    }
    for key in cx.own_keys(object)? {
        if cx.is_element_key(object, key) {
            continue;
        }
        let each = cx.child();
        each.charge(1)?;
        let Some((attrs, ..)) = each.own(object, key)? else { continue };
        // V8 does not look at whether an array's `length` can be written, nor a function's own `prototype`.
        let looked_at = || match key {
            names::LENGTH => !array,
            names::PROTOTYPE => !cx.is_constructor(object) || cx.is_native(object),
            _ => true,
        };
        if attrs.configurable() || (frozen && !attrs.accessor() && attrs.writable() && looked_at()) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn freeze<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = args.get(0);
    if cx.is_object(object) {
        set_integrity(cx, object, true)?;
    }
    Ok(object)
}

fn seal<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = args.get(0);
    if cx.is_object(object) {
        set_integrity(cx, object, false)?;
    }
    Ok(object)
}

fn prevent_extensions<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = args.get(0);
    if cx.is_object(object) && !cx.prevent_extensions(object)? {
        if let Some(Refusal::TrapFalsish { trap, key }) = cx.take_refusal() {
            return Err(trap_falsish(cx, trap, key));
        }
        return Err(cx.type_error("Cannot prevent extensions"));
    }
    Ok(object)
}

fn is_extensible<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = args.get(0);
    Ok(cx.boolean(cx.is_object(object) && cx.is_extensible(object)?))
}

fn is_frozen<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = args.get(0);
    Ok(cx.boolean(!cx.is_object(object) || test_integrity(cx, object, true)?))
}

fn is_sealed<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = args.get(0);
    Ok(cx.boolean(!cx.is_object(object) || test_integrity(cx, object, false)?))
}

fn get_own_property_descriptor<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = cx.to_object(args.get(0))?;
    let key = cx.to_key(args.get(1))?;
    match cx.own(object, key)? {
        Some(property) => from_descriptor(cx, property),
        None => Ok(cx.undefined()),
    }
}

/// Every own name of the global object, enumerable or not, is a list no program is given: what a host puts there
/// is the host's own (a window's hundreds of names in Chrome), so an answer here could not be the same.
pub(crate) fn not_the_global<S: Store>(cx: &Scope<'_, S>, object: Local) -> Result<(), Halt> {
    if cx.class(object) == Class::Global && !cx.vm().allow_global_names() {
        return Err(Halt::Unsupported("the names of the global object"));
    }
    Ok(())
}

fn get_own_property_descriptors<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = cx.to_object(args.get(0))?;
    not_the_global(cx, object)?;
    let out = cx.object()?;
    for key in cx.own_keys(object)? {
        let each = cx.child();
        each.charge(1)?;
        if let Some(property) = each.own(object, key)? {
            let d = from_descriptor(&each, property)?;
            each.create(out, key, d)?;
        }
    }
    Ok(out)
}

/// The own keys that `wanted` picks, as an array.
pub(crate) fn all_keys<'s, S: Store>(cx: &'s Scope<'_, S>, object: Local, wanted: fn(Key) -> bool) -> Out<'s> {
    let keys = cx.own_keys(object)?;
    let out = cx.array()?;
    let mut n = 0;
    for key in keys {
        if !wanted(key) {
            continue;
        }
        let each = cx.child();
        each.charge(1)?;
        let val = each.key_value(key)?;
        if !each.put_element(out, n, val)? {
            each.define(out, Key::Index(n), val, Attrs::DATA)?;
        }
        n += 1;
    }
    Ok(out)
}

fn get_own_property_names<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = cx.to_object(args.get(0))?;
    not_the_global(cx, object)?;
    all_keys(cx, object, |key| !matches!(key, Key::Symbol(_)))
}

fn get_own_property_symbols<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = cx.to_object(args.get(0))?;
    all_keys(cx, object, |key| matches!(key, Key::Symbol(_)))
}

fn get_prototype_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = cx.to_object(args.get(0))?;
    cx.proto(object)
}

fn set_prototype_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = args.get(0);
    if cx.is_nullish(object) {
        return Err(cx.type_error("Object.setPrototypeOf called on null or undefined"));
    }
    let proto = prototype_argument(cx, args.get(1))?;
    if cx.is_object(object) {
        set_prototype_or_throw(cx, object, proto)?;
    }
    Ok(object)
}

fn has_own<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = cx.to_object(args.get(0))?;
    let key = cx.to_key(args.get(1))?;
    Ok(cx.boolean(cx.has_own(object, key)?))
}

fn is<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.boolean(cx.same_value(args.get(0), args.get(1))?))
}

fn has_own_property<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let key = cx.to_key(args.get(0))?;
    let object = cx.to_object(args.this())?;
    Ok(cx.boolean(cx.has_own(object, key)?))
}

fn is_prototype_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let value = args.get(0);
    if !cx.is_object(value) {
        return Ok(cx.boolean(false));
    }
    let object = cx.to_object(args.this())?;
    let walk = cx.child();
    let at = walk.proto(value)?;
    let mut steps = 0usize;
    loop {
        steps += 1;
        if steps > 10_000 {
            return Err(cx.range_error("Maximum call stack size exceeded"));
        }
        walk.charge(1)?;
        if !walk.is_object(at) {
            return Ok(cx.boolean(false));
        }
        if walk.same(at, object) {
            return Ok(cx.boolean(true));
        }
        let step = walk.child();
        let next = step.proto(at)?;
        walk.assign(at, next);
    }
}

fn property_is_enumerable<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let key = cx.to_key(args.get(0))?;
    let object = cx.to_object(args.this())?;
    Ok(cx.boolean(matches!(cx.own(object, key)?, Some((attrs, ..)) if attrs.enumerable())))
}

/// `__defineGetter__` and `__defineSetter__`.
fn define_half<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, getter: bool) -> Out<'s> {
    let object = cx.to_object(args.this())?;
    let f = args.get(1);
    if !cx.is_callable(f) {
        let name = if getter { "__defineGetter__" } else { "__defineSetter__" };
        return Err(cx.type_error(&format!("Object.prototype.{name}: Expecting function")));
    }
    let key = cx.to_key(args.get(0))?;
    let property = Property { getter: getter.then_some(f), setter: (!getter).then_some(f), enumerable: Some(true), configurable: Some(true), ..Property::default() };
    define_or_throw(cx, object, key, &property)?;
    Ok(cx.undefined())
}

fn define_getter<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    define_half(cx, &args, true)
}

fn define_setter<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    define_half(cx, &args, false)
}

/// `__lookupGetter__` and `__lookupSetter__`: that half of the nearest property, when it is an accessor.
/// Unlike [`nearest`], walks through proxies invoking `getOwnPropertyDescriptor` and `getPrototypeOf`.
fn lookup_half<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, getter: bool) -> Out<'s> {
    let object = cx.to_object(args.this())?;
    let key = cx.to_key(args.get(0))?;
    let result = cx.fresh(cx.undefined())?;
    let at = cx.fresh(object)?;
    let mut steps = 0usize;
    loop {
        steps += 1;
        if steps > 10_000 {
            return Err(cx.range_error("Maximum call stack size exceeded"));
        }
        let step = cx.child();
        step.charge(1)?;
        if let Some((attrs, get, set)) = step.own(at, key)? {
            if attrs.accessor() && step.same(get, step.at(intrinsic::NOT_BUILT)) {
                return Err(Halt::Unsupported("the accessor of a built-in that is not there yet"));
            }
            if attrs.accessor() {
                cx.assign(result, if getter { get } else { set });
            }
            return Ok(result);
        }
        let p = step.proto(at)?;
        if !step.is_object(p) {
            return Ok(result);
        }
        cx.assign(at, p);
    }
}

fn lookup_getter<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    lookup_half(cx, &args, true)
}

fn lookup_setter<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    lookup_half(cx, &args, false)
}

fn to_locale_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if cx.is_nullish(args.this()) {
        return Err(cx.type_error("Object.prototype.toLocaleString called on null or undefined"));
    }
    let f = cx.get(args.this(), names::TO_STRING)?;
    if !cx.is_callable(f) {
        return Err(wrong_value(cx, f, " is not a function"));
    }
    cx.call(f, args.this(), &[])
}

/// `Object.prototype.toString`. Until there are symbols only the library can give an object a `Symbol.toStringTag`.
fn to_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = args.this();
    let tag = match cx.kind(this) {
        Kind::Undefined => "Undefined",
        Kind::Null => "Null",
        _ => {
            let object = cx.to_object(this)?;
            let is_array = cx.is_array_for(object, "Object.prototype.toString")?;
            let own = cx.get(object, Key::TO_STRING_TAG)?;
            if cx.is_string(own) {
                // Whatever the string holds, unpaired surrogates too.
                let mut text: Vec<u16> = "[object ".encode_utf16().collect();
                text.extend(cx.units(own));
                text.push(u16::from(b']'));
                return cx.string_units(&text);
            } else if is_array {
                "Array"
            } else if cx.is_callable(object) {
                "Function"
            } else {
                match cx.class(object) {
                    Class::Array => "Array",
                    Class::Error => "Error",
                    Class::Boolean => "Boolean",
                    Class::Number => "Number",
                    Class::String => "String",
                    Class::Arguments => "Arguments",
                    Class::Date => "Date",
                    Class::RegExp => "RegExp",
                    _ => "Object",
                }
            }
        }
    };
    cx.string(&format!("[object {tag}]"))
}

fn value_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    cx.to_object(args.this())
}

fn proto_getter<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = cx.to_object(args.this())?;
    cx.proto(object)
}

fn proto_setter<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (object, proto) = (args.this(), args.get(0));
    if cx.is_nullish(object) {
        return Err(cx.type_error("set Object.prototype.__proto__ called on null or undefined"));
    }
    if cx.is_object(object) && (cx.is_object(proto) || cx.kind(proto) == Kind::Null) {
        set_prototype_or_throw(cx, object, proto)?;
    }
    Ok(cx.undefined())
}
