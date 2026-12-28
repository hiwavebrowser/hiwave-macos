//! `%TypedArray%` and the constructors of the typed arrays: what makes one, what it says of itself and its iterators.
//! How an element is read and written is the interpreter's (`sg_vm::typed`), and so is where its slots are.
//!
//! Every conversion of an argument can run code of the program, which can detach or shorten a buffer. So where the
//! elements are is asked for again after each ([`Scope::view`]), and never carried across one.
use crate::iterator::{iterate, not_iterable, wrong_receiver, Iteration, ENTRIES, KEYS, VALUES};
use crate::map::species;
use crate::message::{complain, tell, wrong_value, Part};
use crate::string::text::work;
use crate::{built, constructor, create_from, element, kept, length_of, link, members, Out};
use sg_vm::typed::slots::{BUFFER, BYTES, LENGTH, OFFSET};
use sg_vm::{intrinsic, names, Args, Attrs, Class, ErrorKind, Halt, Key, Kind, Local, NativeFn, Scope, Store, View};

mod methods;
mod sorting;
mod text;

/// The kinds, each at the number its constructor and the register of its prototype go by.
const KINDS: [(&str, Class); 12] = [
    ("Uint8Array", Class::Uint8Array),
    ("Int8Array", Class::Int8Array),
    ("Uint16Array", Class::Uint16Array),
    ("Int16Array", Class::Int16Array),
    ("Uint32Array", Class::Uint32Array),
    ("Int32Array", Class::Int32Array),
    ("Uint8ClampedArray", Class::Uint8ClampedArray),
    ("Float32Array", Class::Float32Array),
    ("Float64Array", Class::Float64Array),
    ("Float16Array", Class::Float16Array),
    ("BigInt64Array", Class::BigInt64Array),
    ("BigUint64Array", Class::BigUint64Array),
];

/// The most bytes a buffer can have, were there memory for them.
const MOST: u64 = (1 << 35) - 1;
/// The largest index there is, 2^53 - 1.
pub(crate) const MOST_INDEX: f64 = 9_007_199_254_740_991.0;

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.object()?;
    let typed = cx.constructor("TypedArray", 0, abstract_class::<S>)?;
    cx.define(typed, names::PROTOTYPE, proto, Attrs::NONE)?;
    members(&cx, typed, &[built("of", 0, of::<S>), built("from", 1, from::<S>)])?;
    species(&cx, typed)?;
    link(&cx, proto, typed)?;
    getter(&cx, proto, "buffer", buffer::<S>)?;
    getter(&cx, proto, "byteLength", byte_length::<S>)?;
    getter(&cx, proto, "byteOffset", byte_offset::<S>)?;
    getter(&cx, proto, "length", length::<S>)?;
    let on_prototype = [
        built("entries", 0, entries::<S>),
        built("keys", 0, keys::<S>),
        built("values", 0, values::<S>),
        built("at", 1, at::<S>),
        built("copyWithin", 2, methods::copy_within::<S>),
        built("every", 1, methods::every::<S>),
        built("fill", 1, methods::fill::<S>),
        built("filter", 1, methods::filter::<S>),
        built("find", 1, methods::find::<S>),
        built("findIndex", 1, methods::find_index::<S>),
        built("findLast", 1, methods::find_last::<S>),
        built("findLastIndex", 1, methods::find_last_index::<S>),
        built("forEach", 1, methods::for_each::<S>),
        built("includes", 1, methods::includes::<S>),
        built("indexOf", 1, methods::index_of::<S>),
        built("join", 1, methods::join::<S>),
        built("lastIndexOf", 1, methods::last_index_of::<S>),
        built("map", 1, methods::map::<S>),
        built("reverse", 0, methods::reverse::<S>),
        built("reduce", 1, methods::reduce::<S>),
        built("reduceRight", 1, methods::reduce_right::<S>),
        built("set", 1, methods::set::<S>),
        built("slice", 2, methods::slice::<S>),
        built("some", 1, methods::some::<S>),
        built("sort", 1, sorting::sort::<S>),
        built("subarray", 2, methods::subarray::<S>),
        built("toReversed", 0, methods::to_reversed::<S>),
        built("toSorted", 1, sorting::to_sorted::<S>),
        built("with", 2, methods::with::<S>),
        built("toLocaleString", 0, methods::to_locale_string::<S>),
    ];
    members(&cx, proto, &on_prototype)?;
    // One function, `Array.prototype`'s.
    let to_string = cx.get_named(cx.at(intrinsic::ARRAY_PROTO), "toString")?;
    cx.define(proto, cx.key("toString")?, to_string, Attrs::HIDDEN)?;
    let tag = cx.function("get [Symbol.toStringTag]", 0, to_string_tag::<S>)?;
    cx.define_accessor(proto, Key::TO_STRING_TAG, tag, cx.undefined(), Attrs::CONFIGURABLE)?;
    let values = cx.get_named(proto, "values")?;
    cx.keep(kept::TYPED_VALUES, values);
    cx.define(proto, Key::ITERATOR, values, Attrs::HIDDEN)?;
    kind::<0, S>(&cx, typed, proto)?;
    kind::<1, S>(&cx, typed, proto)?;
    kind::<2, S>(&cx, typed, proto)?;
    kind::<3, S>(&cx, typed, proto)?;
    kind::<4, S>(&cx, typed, proto)?;
    kind::<5, S>(&cx, typed, proto)?;
    kind::<6, S>(&cx, typed, proto)?;
    kind::<7, S>(&cx, typed, proto)?;
    kind::<8, S>(&cx, typed, proto)?;
    kind::<9, S>(&cx, typed, proto)?;
    kind::<10, S>(&cx, typed, proto)?;
    kind::<11, S>(&cx, typed, proto)
}

pub(crate) fn getter<S: Store>(cx: &Scope<'_, S>, proto: Local, name: &str, function: NativeFn<S>) -> Result<(), Halt> {
    let getter = cx.function(&format!("get {name}"), 0, function)?;
    cx.define_accessor(proto, cx.key(name)?, getter, cx.undefined(), Attrs::CONFIGURABLE)
}

/// The constructor and prototype of one kind.
fn kind<const KIND: usize, S: Store>(outer: &Scope<'_, S>, typed: Local, typed_proto: Local) -> Result<(), Halt> {
    let cx = outer.child();
    let (name, class) = KINDS[KIND];
    let proto = cx.object_with(typed_proto, Class::Ordinary, 0)?;
    cx.keep(kept::TYPED + KIND, proto);
    let made = constructor(&cx, name, 3, construct::<KIND, S>, proto, &[])?;
    cx.set_proto(made, typed)?;
    link(&cx, proto, made)?;
    let size = cx.key("BYTES_PER_ELEMENT")?;
    for object in [made, proto] {
        cx.define(object, size, cx.int(size_of(class) as i32), Attrs::NONE)?;
    }
    if class == Class::Uint8Array {
        members(&cx, made, &[built("fromBase64", 1, text::from_base64::<S>), built("fromHex", 1, text::from_hex::<S>)])?;
        let on_prototype = [
            built("toBase64", 0, text::to_base64::<S>),
            built("setFromBase64", 1, text::set_from_base64::<S>),
            built("toHex", 0, text::to_hex::<S>),
            built("setFromHex", 1, text::set_from_hex::<S>),
        ];
        members(&cx, proto, &on_prototype)?;
    }
    Ok(())
}

fn size_of(class: Class) -> u32 {
    class.element_size().unwrap_or(1)
}

fn abstract_class<'s, S: Store>(cx: &'s Scope<'_, S>, _: Args<'s>) -> Out<'s> {
    Err(cx.type_error("Abstract class TypedArray not directly constructable"))
}

// ---- what makes one ----

/// The error for a length that cannot be. It shows what the program gave.
fn wrong_length<S: Store>(cx: &Scope<'_, S>, given: Local) -> Halt {
    tell(cx, ErrorKind::Range, &[Part::Text("Invalid typed array length: "), Part::Value(given)])
}

fn wrong_offset<S: Store>(cx: &Scope<'_, S>, given: Local) -> Halt {
    tell(cx, ErrorKind::Range, &[Part::Text("Start offset "), Part::Value(given), Part::Text(" is outside the bounds of the buffer")])
}

pub(crate) fn detached_error<S: Store>(cx: &Scope<'_, S>, method: &str) -> Halt {
    cx.type_error(&format!("Cannot perform {method} on a detached or out-of-bounds ArrayBuffer"))
}

/// `ToIndex`, or `None` where that throws.
fn to_index<S: Store>(cx: &Scope<'_, S>, value: Local) -> Result<Option<u64>, Halt> {
    let index = cx.to_integer(value)?;
    Ok((0.0..=MOST_INDEX).contains(&index).then_some(index as u64))
}

fn construct<'s, const KIND: usize, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (name, class) = KINDS[KIND];
    if args.new_target().is_none() {
        return Err(cx.type_error(&format!("Constructor {name} requires 'new'")));
    }
    let create = || create_from(cx, &args, kept::TYPED + KIND, class, 4);
    let first = args.get(0);
    if !cx.is_object(first) {
        let length = to_index(cx, first)?.ok_or_else(|| wrong_length(cx, first))?;
        let array = create()?;
        allocate(cx, array, length, first)?;
        return Ok(array);
    }
    if matches!(cx.class(first), Class::ArrayBuffer | Class::SharedArrayBuffer) {
        let array = create()?;
        on_buffer(cx, array, name, first, args.get(1), args.get(2))?;
        return Ok(array);
    }
    if cx.class(first).element_size().is_some() {
        // The length is the one from before the constructor's `prototype` is read, which can run code of the program.
        let length = cx.view(first).map_or(0, |view| view.length);
        let array = create()?;
        copy_of(cx, array, first, length)?;
        return Ok(array);
    }
    let iterator = cx.get(first, Key::ITERATOR)?;
    let late = !class.is_bigint_typed() && iterates_unseen(cx, first, iterator)?;
    let source = if cx.is_nullish(iterator) || late {
        first
    } else if cx.is_callable(iterator) {
        list(cx, first, iterator)?
    } else {
        return Err(cx.type_error(
            "TypedArray's constructor requires that the property of the first argument, items[Symbol.iterator], when exists, be a function",
        ));
    };
    let length = length_of(cx, source)?;
    let array = create()?;
    allocate(cx, array, length, cx.number(length as f64))?;
    let source = if late { elements(cx, source, length)? } else { source };
    // Nothing else has the array yet, so its buffer stays as it is.
    for i in 0..length {
        let each = cx.child();
        each.charge(1)?;
        let value = each.get(source, element(&each, i)?)?;
        each.put_typed_element(array, i as u32, value)?;
    }
    Ok(array)
}

/// Whether going through `source` with `iterator` would run no code of the program, and `source` is a typed array or an
/// array of nothing but numbers, `undefined` and holes. Chrome does not iterate then: it takes the length now and the
/// elements once the new array is made, which a constructor of the program or a getter for `prototype` can tell.
fn iterates_unseen<S: Store>(cx: &Scope<'_, S>, source: Local, iterator: Local) -> Result<bool, Halt> {
    if !cx.is_object(source) {
        return Ok(false);
    }
    let is_array = cx.class(source) == Class::Array;
    let usual = if is_array { cx.at(intrinsic::ARRAY_VALUES) } else { cx.at(kept::TYPED_VALUES) };
    if !cx.same(iterator, usual) || (!is_array && cx.view(source).is_none()) {
        return Ok(false);
    }
    let next = cx.own(cx.at(kept::ARRAY_ITERATOR_PROTO), names::NEXT)?;
    if !next.is_some_and(|(attrs, next, _)| !attrs.accessor() && cx.same(next, cx.at(kept::ARRAY_ITERATOR_NEXT))) {
        return Ok(false);
    }
    if !is_array {
        return Ok(true);
    }
    if !cx.is_extensible(source)? {
        return Ok(false);
    }
    for i in 0..length_of(cx, source)? {
        let each = cx.child();
        each.charge(1)?;
        let value = match each.element(source, i as u32)? {
            Some(value) => value,
            None => match each.own(source, element(&each, i)?)? {
                None => continue,
                Some((Attrs::DATA, value, _)) => value,
                Some(_) => return Ok(false),
            },
        };
        if !matches!(each.kind(value), Kind::Int32 | Kind::Double | Kind::Undefined) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The first `length` elements of `source`, in a new array.
fn elements<'s, S: Store>(cx: &'s Scope<'_, S>, source: Local, length: u64) -> Out<'s> {
    let list = cx.array()?;
    for i in 0..length {
        let each = cx.child();
        each.charge(1)?;
        let key = element(&each, i)?;
        each.define(list, key, each.get(source, key)?, Attrs::DATA)?;
    }
    Ok(list)
}

/// Every value `iterable` gives, in an array.
fn list<'s, S: Store>(cx: &'s Scope<'_, S>, iterable: Local, iterator: Local) -> Out<'s> {
    let list = cx.array()?;
    let iteration = Iteration::open_with(cx, iterable, iterator)?;
    for i in 0.. {
        let each = cx.child();
        let Some(value) = iteration.step(&each)? else { break };
        each.define(list, element(&each, i)?, value, Attrs::DATA)?;
    }
    Ok(list)
}

/// Gives a new array bytes of its own, all zero. `given` is what the program asked for, for the error.
fn allocate<S: Store>(cx: &Scope<'_, S>, array: Local, length: u64, given: Local) -> Result<(), Halt> {
    let bytes = length * u64::from(size_of(cx.class(array)));
    if bytes > MOST {
        return Err(wrong_length(cx, given));
    }
    let Some(new) = cx.new_bytes(bytes, None)? else { return Err(cx.range_error("Array buffer allocation failed")) };
    cx.charge(work(bytes as usize))?;
    place(cx, array, new, cx.undefined(), 0, cx.number(length as f64));
    Ok(())
}

/// Transfer host bytes to the current realm without looking up replaceable globals.
pub fn host_buffer<'s, S: Store>(cx: &'s Scope<'_, S>, data: Vec<u8>) -> Out<'s> {
    let buffer = cx.object_with(cx.at(kept::BUFFER), Class::ArrayBuffer, 1)?;
    cx.set_slot(buffer, 0, cx.take_bytes(data)?);
    Ok(buffer)
}

/// A byte view with its original intrinsic prototype and a lazily materialized buffer.
pub fn host_byte_array<'s, S: Store>(cx: &'s Scope<'_, S>, data: Vec<u8>, clamped: bool) -> Out<'s> {
    let class = if clamped { Class::Uint8ClampedArray } else { Class::Uint8Array };
    let array = cx.object_with(proto_of(cx, class), class, 4)?;
    let length = data.len();
    let bytes = cx.take_bytes(data)?;
    place(cx, array, bytes, cx.undefined(), 0, cx.number(length as f64));
    Ok(array)
}

/// Allocate zeroed canvas storage through the same limits as a script-created array.
pub fn blank_pixels<'s, S: Store>(cx: &'s Scope<'_, S>, length: u64) -> Out<'s> {
    let class = Class::Uint8ClampedArray;
    let array = cx.object_with(proto_of(cx, class), class, 4)?;
    allocate(cx, array, length, cx.number(length as f64))?;
    Ok(array)
}

fn place<S: Store>(cx: &Scope<'_, S>, array: Local, bytes: Local, buffer: Local, offset: u64, length: Local) {
    cx.set_slot(array, BYTES, bytes);
    cx.set_slot(array, BUFFER, buffer);
    cx.set_slot(array, OFFSET, cx.number(offset as f64));
    cx.set_slot(array, LENGTH, length);
}

/// `InitializeTypedArrayFromArrayBuffer`. `name` is the constructor's.
fn on_buffer<S: Store>(cx: &Scope<'_, S>, array: Local, name: &str, buffer: Local, first: Local, length: Local) -> Result<(), Halt> {
    let size = u64::from(size_of(cx.class(array)));
    let offset = to_index(cx, first)?.ok_or_else(|| wrong_offset(cx, first))?;
    if offset % size != 0 {
        return Err(cx.range_error(&format!("start offset of {name} should be a multiple of {size}")));
    }
    let wanted = if cx.is_undefined(length) { None } else { Some(to_index(cx, length)?.ok_or_else(|| wrong_length(cx, length))?) };
    let bytes = cx.slot(buffer, 0)?;
    let info = cx.bytes_info(bytes);
    if info.detached {
        return Err(cx.type_error("Cannot perform Construct on a detached ArrayBuffer"));
    }
    let length = match wanted {
        // Both are at most 2^53: the sum of these is far below 2^64.
        Some(wanted) if offset + wanted * size > info.length => return Err(wrong_length(cx, length)),
        Some(wanted) => cx.number(wanted as f64),
        None if info.maximum.is_none() && info.length % size != 0 => {
            return Err(cx.range_error(&format!("byte length of {name} should be a multiple of {size}")));
        }
        None if offset > info.length => return Err(wrong_offset(cx, first)),
        None if info.maximum.is_some() => cx.undefined(),
        None => cx.number(((info.length - offset) / size) as f64),
    };
    place(cx, array, bytes, buffer, offset, length);
    Ok(())
}

/// `InitializeTypedArrayFromTypedArray`. The new array gets `length` elements; those `source` no longer has are
/// `undefined`, made a number.
fn copy_of<S: Store>(cx: &Scope<'_, S>, array: Local, source: Local, length: u64) -> Result<(), Halt> {
    let Some(view) = cx.view(source) else { return Err(detached_error(cx, "Construct")) };
    let (src_class, dst_class) = (cx.class(source), cx.class(array));
    if src_class.is_bigint_typed() != dst_class.is_bigint_typed() {
        return Err(cx.type_error("Cannot mix BigInt and other types, use explicit conversions"));
    }
    allocate(cx, array, length, cx.number(length as f64))?;
    let there = view.length.min(length);
    // Same representation (including BigInt64Array <-> BigUint64Array): copy raw bytes directly.
    if src_class == dst_class || (src_class.is_bigint_typed() && dst_class.is_bigint_typed()) {
        let count = there * u64::from(size_of(dst_class));
        if !cx.copy_bytes((cx.slot(source, BYTES)?, view.offset), (cx.slot(array, BYTES)?, 0), count) {
            return Err(Halt::Unsupported("a copy of a typed array that does not fit"));
        }
    } else {
        for i in 0..there {
            let each = cx.child();
            each.charge(1)?;
            let value = each.get(source, element(&each, i)?)?;
            each.put_number(array, i as u32, each.to_number(value)?);
        }
    }
    for i in there..length {
        cx.charge(1)?;
        if dst_class.is_bigint_typed() {
            return Err(cx.type_error("Cannot convert undefined to a BigInt"));
        }
        cx.put_number(array, i as u32, f64::NAN);
    }
    Ok(())
}

/// The prototype the realm made for the typed arrays of `class`.
fn proto_of<'s, S: Store>(cx: &'s Scope<'_, S>, class: Class) -> Local<'s> {
    cx.at(kept::TYPED + KINDS.iter().position(|(_, of)| *of == class).unwrap_or(0))
}

fn name_of(class: Class) -> &'static str {
    KINDS.iter().find(|(_, of)| *of == class).map_or("", |(name, _)| name)
}

/// A new typed array of `class` with so many zeros. The same as calling the realm's own constructor with the length, which
/// runs nothing of the program.
fn make<'s, S: Store>(cx: &'s Scope<'_, S>, class: Class, length: u64) -> Out<'s> {
    let array = cx.object_with(proto_of(cx, class), class, 4)?;
    allocate(cx, array, length, cx.number(length as f64))?;
    Ok(array)
}

/// `ValidateTypedArray` for what a constructor made.
fn checked<S: Store>(cx: &Scope<'_, S>, new: Local, method: &str) -> Result<View, Halt> {
    if !cx.is_object(new) || cx.class(new).element_size().is_none() {
        return Err(wrong_receiver(cx, new, method));
    }
    cx.view(new).ok_or_else(|| detached_error(cx, method))
}

/// `TypedArrayCreateFromCtor` with a length. `method` is the name an error gives the method.
fn create_with<'s, S: Store>(cx: &'s Scope<'_, S>, constructor: Local, length: u64, method: &str) -> Out<'s> {
    let new = cx.construct(constructor, &[cx.number(length as f64)])?;
    if checked(cx, new, method)?.length < length {
        return Err(cx.type_error("Derived TypedArray constructor created an array which was too small"));
    }
    Ok(new)
}

fn this_constructor<'s, S: Store>(cx: &Scope<'_, S>, args: &Args<'s>) -> Out<'s> {
    let this = args.this();
    if cx.is_constructor(this) {
        Ok(this)
    } else {
        Err(complain(cx, "", this, " is not a constructor"))
    }
}

fn of<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let constructor = this_constructor(cx, &args)?;
    let array = create_with(cx, constructor, args.len() as u64, "%TypedArray%.of")?;
    for (i, item) in args.iter().enumerate() {
        cx.set_as(array, Key::Index(i as u32), item, array)?;
    }
    Ok(array)
}

fn from<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    const NAME: &str = "%TypedArray%.from";
    let constructor = this_constructor(cx, &args)?;
    let (items, map) = (args.get(0), args.get(1));
    if !cx.is_undefined(map) && !cx.is_callable(map) {
        return Err(wrong_value(cx, map, " is not a function"));
    }
    if cx.is_nullish(items) {
        return Err(not_iterable(cx, items));
    }
    let iterator = cx.get(items, Key::ITERATOR)?;
    let source = if cx.is_nullish(iterator) || (cx.is_undefined(map) && iterates_unseen(cx, items, iterator)?) {
        cx.to_object(items)?
    } else if cx.is_callable(iterator) {
        list(cx, items, iterator)?
    } else {
        return Err(
            cx.type_error("%TypedArray%.from requires that the property of the first argument, items[Symbol.iterator], when exists, be a function")
        );
    };
    let length = length_of(cx, source)?;
    let array = create_with(cx, constructor, length, NAME)?;
    for i in 0..length {
        let each = cx.child();
        each.charge(1)?;
        let mut value = each.get(source, element(&each, i)?)?;
        if !each.is_undefined(map) {
            value = each.call(map, args.get(2), &[value, each.number(i as f64)])?;
        }
        each.set_as(array, element(&each, i)?, value, array)?;
    }
    Ok(array)
}

// ---- %TypedArray%.prototype ----

/// `this`, which must be a typed array.
fn this_array<'s, S: Store>(cx: &Scope<'_, S>, args: &Args<'s>, method: &str) -> Out<'s> {
    let this = args.this();
    if cx.is_object(this) && cx.class(this).element_size().is_some() {
        Ok(this)
    } else {
        Err(wrong_receiver(cx, this, method))
    }
}

fn buffer<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    buffer_of(cx, this_array(cx, &args, "get %TypedArray%.prototype.buffer")?)
}

fn buffer_of<'s, S: Store>(cx: &'s Scope<'_, S>, this: Local) -> Out<'s> {
    let buffer = cx.slot(this, BUFFER)?;
    if !cx.is_undefined(buffer) {
        return Ok(buffer);
    }
    // Nobody could tell that it was not there before.
    let buffer = cx.object_with(cx.at(kept::BUFFER), Class::ArrayBuffer, 1)?;
    cx.set_slot(buffer, 0, cx.slot(this, BYTES)?);
    cx.set_slot(this, BUFFER, buffer);
    Ok(buffer)
}

fn byte_length<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = this_array(cx, &args, "get TypedArray.prototype.byteLength")?;
    let length = cx.view(this).map_or(0, |view| view.length * u64::from(size_of(cx.class(this))));
    Ok(cx.number(length as f64))
}

fn byte_offset<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = this_array(cx, &args, "get TypedArray.prototype.byteOffset")?;
    Ok(cx.number(cx.view(this).map_or(0, |view| view.offset) as f64))
}

fn length<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = this_array(cx, &args, "get TypedArray.prototype.length")?;
    Ok(cx.number(cx.view(this).map_or(0, |view| view.length) as f64))
}

/// The name of the kind, or `undefined` for what is no typed array.
fn to_string_tag<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let this = args.this();
    let kind = KINDS.iter().find(|(_, class)| cx.is_object(this) && cx.class(this) == *class);
    kind.map_or(Ok(cx.undefined()), |(name, _)| cx.string(name))
}

fn iterator<'s, S: Store>(cx: &'s Scope<'_, S>, args: &Args<'s>, gives: i32, detached: &str) -> Out<'s> {
    let this = args.this();
    if !cx.is_object(this) || cx.class(this).element_size().is_none() {
        return Err(cx.type_error("this is not a typed array."));
    }
    if cx.view(this).is_none() {
        return Err(cx.type_error(detached));
    }
    iterate(cx, this, gives)
}

fn entries<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    iterator(cx, &args, ENTRIES, "Cannot perform %TypedArray%.prototype.entries on a detached or out-of-bounds ArrayBuffer")
}

fn keys<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    iterator(cx, &args, KEYS, "Cannot perform %TypedArray%.prototype.keys on a detached ArrayBuffer")
}

fn values<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    iterator(cx, &args, VALUES, "Cannot perform %TypedArray%.prototype.values on a detached or out-of-bounds ArrayBuffer")
}

fn at<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    const NAME: &str = "%TypedArray%.prototype.at";
    let this = this_array(cx, &args, NAME)?;
    let Some(view) = cx.view(this) else { return Err(detached_error(cx, NAME)) };
    let n = cx.to_integer(args.get(0))?;
    // Counted from the length before the conversion; what is gone since then is `undefined`.
    let index = if n < 0.0 { view.length as f64 + n } else { n };
    if index < 0.0 || index >= view.length as f64 {
        return Ok(cx.undefined());
    }
    cx.get(this, element(cx, index as u64)?)
}
