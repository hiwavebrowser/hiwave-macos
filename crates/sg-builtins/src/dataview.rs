//! `DataView`: an object with a typed array's slots, whose elements are its bytes. Each of its methods reads or writes a
//! number of one kind at any of them, the highest byte first unless the program says otherwise.
//!
//! Converting an argument can run code of the program, which can shorten or detach the buffer. So the view is only
//! looked at after the last conversion.
use crate::iterator::wrong_receiver;
use crate::message::{tell, Part};
use crate::typed::{detached_error, getter, MOST_INDEX};
use crate::{built, constructor, create_from, kept, link, members, Out};
use sg_vm::typed::slots::{BUFFER, BYTES, LENGTH, OFFSET};
use sg_vm::{Args, Attrs, Class, ErrorKind, Halt, Key, Local, Scope, Store};

/// The names of a kind's two methods in errors, and the typed array with such elements.
const KINDS: [(&str, &str, Class); 11] = [
    ("DataView.prototype.getInt8", "DataView.prototype.setInt8", Class::Int8Array),
    ("DataView.prototype.getUint8", "DataView.prototype.setUint8", Class::Uint8Array),
    ("DataView.prototype.getInt16", "DataView.prototype.setInt16", Class::Int16Array),
    ("DataView.prototype.getUint16", "DataView.prototype.setUint16", Class::Uint16Array),
    ("DataView.prototype.getInt32", "DataView.prototype.setInt32", Class::Int32Array),
    ("DataView.prototype.getUint32", "DataView.prototype.setUint32", Class::Uint32Array),
    ("DataView.prototype.getFloat32", "DataView.prototype.setFloat32", Class::Float32Array),
    ("DataView.prototype.getFloat64", "DataView.prototype.setFloat64", Class::Float64Array),
    ("DataView.prototype.getFloat16", "DataView.prototype.setFloat16", Class::Float16Array),
    ("DataView.prototype.getBigInt64", "DataView.prototype.setBigInt64", Class::BigInt64Array),
    ("DataView.prototype.getBigUint64", "DataView.prototype.setBigUint64", Class::BigUint64Array),
];

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.object()?;
    cx.keep(kept::DATA_VIEW, proto);
    let made = constructor(&cx, "DataView", 1, construct::<S>, proto, &[])?;
    link(&cx, proto, made)?;
    getter(&cx, proto, "buffer", buffer::<S>)?;
    getter(&cx, proto, "byteLength", byte_length::<S>)?;
    getter(&cx, proto, "byteOffset", byte_offset::<S>)?;
    let methods = [
        built("getInt8", 1, get::<0, S>),
        built("setInt8", 2, set::<0, S>),
        built("getUint8", 1, get::<1, S>),
        built("setUint8", 2, set::<1, S>),
        built("getInt16", 1, get::<2, S>),
        built("setInt16", 2, set::<2, S>),
        built("getUint16", 1, get::<3, S>),
        built("setUint16", 2, set::<3, S>),
        built("getInt32", 1, get::<4, S>),
        built("setInt32", 2, set::<4, S>),
        built("getUint32", 1, get::<5, S>),
        built("setUint32", 2, set::<5, S>),
        built("getFloat32", 1, get::<6, S>),
        built("setFloat32", 2, set::<6, S>),
        built("getFloat64", 1, get::<7, S>),
        built("setFloat64", 2, set::<7, S>),
        built("getBigInt64", 1, get::<9, S>),
        built("setBigInt64", 2, set::<9, S>),
        built("getBigUint64", 1, get::<10, S>),
        built("setBigUint64", 2, set::<10, S>),
        built("getFloat16", 1, get::<8, S>),
        built("setFloat16", 2, set::<8, S>),
    ];
    members(&cx, proto, &methods)?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("DataView")?, Attrs::CONFIGURABLE)
}

// ---- the constructor ----

fn wrong_offset<S: Store>(cx: &Scope<'_, S>, offset: f64) -> Halt {
    tell(cx, ErrorKind::Range, &[Part::Text("Start offset "), Part::Value(cx.number(offset)), Part::Text(" is outside the bounds of the buffer")])
}

fn wrong_length<S: Store>(cx: &Scope<'_, S>, length: Local) -> Halt {
    tell(cx, ErrorKind::Range, &[Part::Text("Invalid DataView length "), Part::Value(length)])
}

/// The length of the buffer now, and whether it can change.
fn length_now<S: Store>(cx: &Scope<'_, S>, bytes: Local) -> Result<(f64, bool), Halt> {
    let info = cx.bytes_info(bytes);
    if info.detached {
        return Err(cx.type_error("Cannot perform DataView constructor on a detached ArrayBuffer"));
    }
    Ok((info.length as f64, info.maximum.is_some()))
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_none() {
        return Err(cx.type_error("Constructor DataView requires 'new'"));
    }
    let buffer = args.get(0);
    if !cx.is_object(buffer) || !matches!(cx.class(buffer), Class::ArrayBuffer | Class::SharedArrayBuffer) {
        return Err(cx.type_error("First argument to DataView constructor must be an ArrayBuffer"));
    }
    let bytes = cx.slot(buffer, 0)?;
    // Whole numbers, the sums of which are exact as far as a buffer goes.
    let offset = cx.to_integer(args.get(1))?;
    if !(0.0..=MOST_INDEX).contains(&offset) {
        return Err(wrong_offset(cx, offset));
    }
    let (there, _) = length_now(cx, bytes)?;
    if offset > there {
        return Err(wrong_offset(cx, offset));
    }
    let wanted = if cx.is_undefined(args.get(2)) { None } else { Some(cx.to_integer(args.get(2))?) };
    if let Some(wanted) = wanted.filter(|&wanted| wanted < 0.0 || offset + wanted > there) {
        return Err(wrong_length(cx, cx.number(wanted)));
    }
    let view = create_from(cx, &args, kept::DATA_VIEW, Class::DataView, 4)?;
    // The length and the constructor's `prototype` could change the buffer.
    let (there, can_change) = length_now(cx, bytes)?;
    if offset > there {
        return Err(wrong_offset(cx, offset));
    }
    let length = match wanted {
        // Chrome does not say here which length.
        Some(wanted) if offset + wanted > there => return Err(wrong_length(cx, cx.undefined())),
        Some(wanted) => cx.number(wanted),
        None if can_change => cx.undefined(),
        None => cx.number(there - offset),
    };
    cx.set_slot(view, BYTES, bytes);
    cx.set_slot(view, BUFFER, buffer);
    cx.set_slot(view, OFFSET, cx.number(offset));
    cx.set_slot(view, LENGTH, length);
    Ok(view)
}

// ---- DataView.prototype ----

/// `this`, which must be a `DataView`. `method` is the name an error gives the method.
fn this_view<'s, S: Store>(cx: &Scope<'_, S>, args: &Args<'s>, method: &str) -> Out<'s> {
    let this = args.this();
    if cx.is_object(this) && cx.class(this) == Class::DataView {
        Ok(this)
    } else {
        Err(wrong_receiver(cx, this, method))
    }
}

fn buffer<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    cx.slot(this_view(cx, &args, "get DataView.prototype.buffer")?, BUFFER)
}

fn byte_length<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    const NAME: &str = "get DataView.prototype.byteLength";
    let view = cx.data_view(this_view(cx, &args, NAME)?).ok_or_else(|| detached_error(cx, NAME))?;
    Ok(cx.number(view.length as f64))
}

fn byte_offset<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    const NAME: &str = "get DataView.prototype.byteOffset";
    let view = cx.data_view(this_view(cx, &args, NAME)?).ok_or_else(|| detached_error(cx, NAME))?;
    Ok(cx.number(view.offset as f64))
}

fn outside<S: Store>(cx: &Scope<'_, S>) -> Halt {
    cx.range_error("Offset is outside the bounds of the DataView")
}

/// The place in a view that a program asks for, which can still be behind its end.
fn position<S: Store>(cx: &Scope<'_, S>, value: Local) -> Result<u64, Halt> {
    let position = cx.to_integer(value)?;
    if (0.0..=MOST_INDEX).contains(&position) {
        Ok(position as u64)
    } else {
        Err(outside(cx))
    }
}

/// Where in the buffer an element of `class` at `position` of the view is. Nothing of the program may run after this.
fn place<S: Store>(cx: &Scope<'_, S>, this: Local, position: u64, class: Class, method: &str) -> Result<u64, Halt> {
    let view = cx.data_view(this).ok_or_else(|| detached_error(cx, method))?;
    // The position is at most 2^53.
    if position + u64::from(class.element_size().unwrap_or(1)) > view.length {
        return Err(outside(cx));
    }
    Ok(view.offset + position)
}

fn get<'s, const KIND: usize, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (method, _, class) = KINDS[KIND];
    let this = this_view(cx, &args, method)?;
    let position = position(cx, args.get(0))?;
    let at = place(cx, this, position, class, method)?;
    let value = cx.read_as(class, cx.slot(this, BYTES)?, at, cx.to_boolean(args.get(1)))?;
    value.ok_or(Halt::Unsupported("a number of a DataView that is not all there"))
}

fn set<'s, const KIND: usize, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let (_, method, class) = KINDS[KIND];
    let this = this_view(cx, &args, method)?;
    let position = position(cx, args.get(0))?;
    let written = if class.is_bigint_typed() {
        let bits = cx.to_bigint_bits(args.get(1))?;
        let at = place(cx, this, position, class, method)?;
        cx.write_bigint_as(cx.slot(this, BYTES)?, at, bits, cx.to_boolean(args.get(2)))
    } else {
        let value = cx.to_number(args.get(1))?;
        let at = place(cx, this, position, class, method)?;
        cx.write_as(class, cx.slot(this, BYTES)?, at, value, cx.to_boolean(args.get(2)))
    };
    if written {
        Ok(cx.undefined())
    } else {
        Err(Halt::Unsupported("a number of a DataView that is not all there"))
    }
}
