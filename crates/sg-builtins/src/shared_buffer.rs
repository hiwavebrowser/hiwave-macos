//! `SharedArrayBuffer` (ECMA-262 §25.2): fixed-length and growable shared byte storage.
use crate::array::{relative, relative_end};
use crate::buffer::{fill, getter, species_constructor, wanted_maximum, INDEX, MOST, MOST_MAXIMUM, NO_MEMORY, WRONG_LENGTH, WRONG_MAXIMUM};
use crate::iterator::wrong_receiver;
use crate::map::species;
use crate::string::text::work;
use crate::{built, create_from, kept, link, members, Out};
use sg_vm::{intrinsic, names, Args, Attrs, Class, Halt, Key, Local, Scope, Store, Vm};

/// Initializes `%SharedArrayBuffer.prototype%` and its constructor without exposing `globalThis.SharedArrayBuffer`
/// (preserving non-cross-origin-isolated Chrome parity unless [`install`] is called).
pub(crate) fn init<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.object()?;
    cx.keep(kept::SHARED_BUFFER, proto);
    let ctor = cx.constructor("SharedArrayBuffer", 1, construct::<S>)?;
    cx.define(ctor, names::PROTOTYPE, proto, Attrs::NONE)?;
    species(&cx, ctor)?;
    link(&cx, proto, ctor)?;
    getter(&cx, proto, "byteLength", byte_length::<S>)?;
    getter(&cx, proto, "maxByteLength", max_byte_length::<S>)?;
    getter(&cx, proto, "growable", growable::<S>)?;
    members(&cx, proto, &[built("grow", 1, grow::<S>), built("slice", 2, slice::<S>)])?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("SharedArrayBuffer")?, Attrs::CONFIGURABLE)
}

/// Exposes `SharedArrayBuffer` on `globalThis` (for cross-origin-isolated pages and standalone JS shells).
pub fn install<S: Store>(vm: &Vm<S>) -> Result<(), Halt> {
    let cx = vm.scope();
    let proto = cx.at(kept::SHARED_BUFFER);
    if !cx.is_object(proto) {
        return Ok(());
    }
    let ctor = cx.get(proto, names::CONSTRUCTOR)?;
    let global = cx.at(intrinsic::GLOBAL);
    cx.define(global, cx.key("SharedArrayBuffer")?, ctor, Attrs::HIDDEN)
}

fn bytes_of<'s, S: Store>(cx: &'s Scope<'_, S>, value: Local, method: &str) -> Out<'s> {
    if !cx.is_object(value) || cx.class(value) != Class::SharedArrayBuffer {
        return Err(wrong_receiver(cx, value, method));
    }
    cx.slot(value, 0)
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_none() {
        return Err(cx.type_error("Constructor SharedArrayBuffer requires 'new'"));
    }
    let length = cx.to_integer(args.get(0))?;
    if length < 0.0 {
        return Err(cx.range_error(WRONG_LENGTH));
    }
    let maximum = wanted_maximum(cx, args.get(1), length)?;
    let buffer = create_from(cx, &args, kept::SHARED_BUFFER, Class::SharedArrayBuffer, 1)?;
    if length > MOST {
        return Err(cx.range_error(WRONG_LENGTH));
    }
    if let Some(maximum) = maximum.filter(|&maximum| maximum > MOST_MAXIMUM) {
        let wrong = if maximum <= MOST && length > MOST_MAXIMUM { WRONG_LENGTH } else { WRONG_MAXIMUM };
        return Err(cx.range_error(wrong));
    }
    fill(cx, buffer, length as u64, maximum.map(|m| m as u64))?;
    Ok(buffer)
}

fn byte_length<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let bytes = bytes_of(cx, args.this(), "get SharedArrayBuffer.prototype.byteLength")?;
    Ok(cx.number(cx.bytes_info(bytes).length as f64))
}

fn max_byte_length<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let info = cx.bytes_info(bytes_of(cx, args.this(), "get SharedArrayBuffer.prototype.maxByteLength")?);
    Ok(cx.number(info.maximum.unwrap_or(info.length) as f64))
}

fn growable<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let bytes = bytes_of(cx, args.this(), "get SharedArrayBuffer.prototype.growable")?;
    Ok(cx.boolean(cx.bytes_info(bytes).maximum.is_some()))
}

fn grow<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    const NAME: &str = "SharedArrayBuffer.prototype.grow";
    let this = args.this();
    let bytes = bytes_of(cx, this, NAME)?;
    if cx.bytes_info(bytes).maximum.is_none() {
        return Err(wrong_receiver(cx, this, NAME));
    }
    let length = cx.to_integer(args.get(0))?;
    let info = cx.bytes_info(bytes);
    if !INDEX.contains(&length) || length < info.length as f64 || info.maximum.is_none_or(|m| length > m as f64) {
        return Err(cx.range_error(&format!("{NAME}: Invalid length parameter")));
    }
    let length = length as u64;
    cx.charge(work((length - info.length) as usize))?;
    if !cx.set_bytes_length(bytes, length)? {
        return Err(cx.range_error(NO_MEMORY));
    }
    Ok(cx.undefined())
}

fn slice<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    const NAME: &str = "SharedArrayBuffer.prototype.slice";
    let this = args.this();
    let from = bytes_of(cx, this, NAME)?;
    let info = cx.bytes_info(from);
    let first = relative(cx, args.get(0), info.length)?;
    let count = relative_end(cx, args.get(1), info.length)?.saturating_sub(first);
    let (new, to) = match species_constructor(cx, this)? {
        Some(species) => {
            let new = cx.construct(species, &[cx.number(count as f64)])?;
            let to = bytes_of(cx, new, NAME)?;
            let to_info = cx.bytes_info(to);
            if cx.same(new, this) {
                return Err(cx.type_error("SharedArrayBuffer subclass returned this from species constructor"));
            }
            if to_info.length < count {
                return Err(cx.type_error("Derived SharedArrayBuffer constructor created a buffer which was too small"));
            }
            (new, to)
        }
        None => {
            let new = cx.object_with(cx.at(kept::SHARED_BUFFER), Class::SharedArrayBuffer, 1)?;
            fill(cx, new, count, None)?;
            (new, cx.slot(new, 0)?)
        }
    };
    let now = cx.bytes_info(from);
    let count = count.min(now.length.saturating_sub(first));
    cx.charge(work(count as usize))?;
    if count > 0 && !cx.copy_bytes((from, first), (to, 0), count) {
        return Err(Halt::Unsupported("a slice of a SharedArrayBuffer that does not fit"));
    }
    Ok(new)
}
