//! `Object` and `Object.prototype`.
use crate::iterator::Iteration;
use crate::message::complain;
use crate::{built, constructor, create_from, is_absent, kept, lacking, link, members, Out};
use sg_vm::{intrinsic, names, Args, Attrs, Class, Halt, Key, Kind, Local, Property, Scope, Store};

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
        lacking("groupBy"),
    ];
    let object = constructor(&cx, "Object", 1, construct::<S>, proto, &statics)?;
    cx.keep(kept::OBJECT, object);
    link(&cx, proto, object)?;
    let on_prototype = [
        lacking("__defineGetter__"),
        lacking("__defineSetter__"),
        built("hasOwnProperty", 1, has_own_property::<S>),
        lacking("__lookupGetter__"),
        lacking("__lookupSetter__"),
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
    if args.new_target().is_some_and(|target| !cx.same_value(target, args.callee())) {
        return create_from(cx, &args, intrinsic::OBJECT_PROTO, Class::Ordinary, 0);
    }
    let value = args.get(0);
    if cx.is_nullish(value) {
        return cx.object();
    }
    cx.to_object(value)
}

fn is_object_or_null<S: Store>(cx: &Scope<'_, S>, value: Local) -> bool {
    cx.is_object(value) || cx.kind(value) == Kind::Null
}

/// `[[SetPrototypeOf]]`. `Object.prototype` keeps the prototype it has.
fn set_prototype<S: Store>(cx: &Scope<'_, S>, object: Local, proto: Local) -> Result<bool, Halt> {
    if cx.same(object, cx.at(intrinsic::OBJECT_PROTO)) {
        let scope = cx.child();
        let now = scope.proto(object)?;
        return Ok(scope.same(now, proto));
    }
    Ok(cx.set_proto(object, proto))
}

/// `ToPropertyDescriptor`.
fn to_descriptor<'s, S: Store>(cx: &'s Scope<'_, S>, object: Local<'s>) -> Result<Property<'s>, Halt> {
    if !cx.is_object(object) {
        return Err(cx.type_error("Property description must be an object"));
    }
    let field = |key: Key| -> Result<Option<Local<'s>>, Halt> {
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
            return Err(cx.type_error("Getter must be a function"));
        }
    }
    let setter = field(names::SET)?;
    if let Some(s) = setter {
        if !cx.is_undefined(s) && !cx.is_callable(s) {
            return Err(cx.type_error("Setter must be a function"));
        }
    }
    if (getter.is_some() || setter.is_some()) && (value.is_some() || writable.is_some()) {
        return Err(cx.type_error("Invalid property descriptor. Cannot both specify accessors and a value or writable attribute"));
    }
    Ok(Property { value, getter, setter, writable, enumerable, configurable })
}

/// `FromPropertyDescriptor`, of a property that exists.
fn from_descriptor<'s, S: Store>(cx: &'s Scope<'_, S>, (attrs, value, setter): (Attrs, Local, Local)) -> Out<'s> {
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
    if cx.define_own(object, key, property)? {
        Ok(())
    } else {
        Err(cx.type_error("Cannot redefine property"))
    }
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
        for key in scope.own_keys(from)? {
            let each = scope.child();
            each.charge(1)?;
            let Some((attrs, ..)) = each.own(from, key)? else { continue };
            if attrs.enumerable() {
                let v = each.get(from, key)?;
                each.set(to, key, v)?;
            }
        }
    }
    Ok(to)
}

fn create<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let proto = args.get(0);
    if !is_object_or_null(cx, proto) {
        return Err(cx.type_error("Object prototype may only be an Object or null"));
    }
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

/// `EnumerableOwnProperties`.
fn enumerable_own<'s, S: Store>(cx: &'s Scope<'_, S>, value: Local<'s>, listed: Listed) -> Out<'s> {
    let object = cx.to_object(value)?;
    let keys = cx.own_keys(object)?;
    let out = cx.array()?;
    let mut n = 0;
    for key in keys {
        if matches!(key, Key::Symbol(_)) {
            continue;
        }
        let each = cx.child();
        each.charge(1)?;
        let Some((attrs, ..)) = each.own(object, key)? else { continue };
        if !attrs.enumerable() {
            continue;
        }
        let item = match listed {
            Listed::Keys => each.key_value(key)?,
            Listed::Values => each.get(object, key)?,
            Listed::Entries => {
                let name = each.key_value(key)?;
                let v = each.get(object, key)?;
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

fn keys<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    enumerable_own(cx, args.get(0), Listed::Keys)
}

fn values<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    enumerable_own(cx, args.get(0), Listed::Values)
}

/// `SetIntegrityLevel`.
fn set_integrity<S: Store>(cx: &Scope<'_, S>, object: Local, frozen: bool) -> Result<(), Halt> {
    cx.prevent_extensions(object);
    for key in cx.own_keys(object)? {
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
    Ok(())
}

/// `TestIntegrityLevel`.
fn test_integrity<S: Store>(cx: &Scope<'_, S>, object: Local, frozen: bool) -> Result<bool, Halt> {
    if cx.is_extensible(object) {
        return Ok(false);
    }
    for key in cx.own_keys(object)? {
        let each = cx.child();
        each.charge(1)?;
        let Some((attrs, ..)) = each.own(object, key)? else { continue };
        if attrs.configurable() || (frozen && !attrs.accessor() && attrs.writable()) {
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
    if cx.is_object(object) {
        cx.prevent_extensions(object);
    }
    Ok(object)
}

fn is_extensible<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = args.get(0);
    Ok(cx.boolean(cx.is_object(object) && cx.is_extensible(object)))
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
fn not_the_global<S: Store>(cx: &Scope<'_, S>, object: Local) -> Result<(), Halt> {
    if cx.class(object) == Class::Global {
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

fn get_own_property_names<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = cx.to_object(args.get(0))?;
    not_the_global(cx, object)?;
    let keys = cx.own_keys(object)?;
    let out = cx.array()?;
    let mut n = 0;
    for key in keys {
        if matches!(key, Key::Symbol(_)) {
            continue;
        }
        let each = cx.child();
        each.charge(1)?;
        let name = each.key_value(key)?;
        each.define(out, Key::Index(n), name, Attrs::DATA)?;
        n += 1;
    }
    Ok(out)
}

fn get_own_property_symbols<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = cx.to_object(args.get(0))?;
    let keys = cx.own_keys(object)?;
    let out = cx.array()?;
    let mut n = 0;
    for key in keys {
        if !matches!(key, Key::Symbol(_)) {
            continue;
        }
        let each = cx.child();
        each.charge(1)?;
        let symbol = each.key_value(key)?;
        each.define(out, Key::Index(n), symbol, Attrs::DATA)?;
        n += 1;
    }
    Ok(out)
}

fn get_prototype_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = cx.to_object(args.get(0))?;
    cx.proto(object)
}

fn set_prototype_of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (object, proto) = (args.get(0), args.get(1));
    if cx.is_nullish(object) {
        return Err(cx.type_error("Object.setPrototypeOf called on null or undefined"));
    }
    if !is_object_or_null(cx, proto) {
        return Err(cx.type_error("Object prototype may only be an Object or null"));
    }
    if cx.is_object(object) && !set_prototype(cx, object, proto)? {
        return Err(cx.type_error("Cannot set the prototype of this object"));
    }
    Ok(object)
}

fn has_own<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let object = cx.to_object(args.get(0))?;
    let key = cx.to_key(args.get(1))?;
    Ok(cx.boolean(cx.has_own(object, key)?))
}

fn is<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    Ok(cx.boolean(cx.same_value(args.get(0), args.get(1))))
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
    loop {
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

fn to_locale_string<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let f = cx.get(args.this(), names::TO_STRING)?;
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
            let own = cx.get(object, Key::TO_STRING_TAG)?;
            if cx.is_string(own) {
                // Whatever the string holds, unpaired surrogates too.
                let mut text: Vec<u16> = "[object ".encode_utf16().collect();
                text.extend(cx.units(own));
                text.push(u16::from(b']'));
                return cx.string_units(&text);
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
        return Err(cx.type_error("Object.prototype.__proto__ called on null or undefined"));
    }
    if is_object_or_null(cx, proto) && cx.is_object(object) && !set_prototype(cx, object, proto)? {
        return Err(cx.type_error("Cannot set the prototype of this object"));
    }
    Ok(cx.undefined())
}
