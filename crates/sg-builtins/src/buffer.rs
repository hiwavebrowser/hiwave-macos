//! `ArrayBuffer`: an object whose slot 0 is its bytes, which the store keeps ([`Scope::new_bytes`]).
//!
//! Converting an argument can run code of the program, which can change the buffer's length or give its bytes away.
//! So the length is asked for again after every conversion, and never carried across one.
use crate::array::{relative, relative_end};
use crate::iterator::wrong_receiver;
use crate::map::species;
use crate::string::text::work;
use crate::{built, constructor, create_from, kept, link, members, Out};
use sg_vm::{names, Args, Attrs, Class, Halt, Key, Local, NativeFn, Scope, Store};

/// The longest buffer there can be, were there memory for it, and the longest maximum. A maximum is held in whole pages.
pub(crate) const MOST: f64 = 34_359_738_367.0;
pub(crate) const MOST_MAXIMUM: f64 = 34_359_721_984.0;
/// The lengths `resize` / `grow` take, before it looks at the maximum.
pub(crate) const INDEX: std::ops::RangeInclusive<f64> = 0.0..=9_007_199_254_740_991.0;

pub(crate) const WRONG_LENGTH: &str = "Invalid array buffer length";
pub(crate) const WRONG_MAXIMUM: &str = "Invalid array buffer max length";
pub(crate) const NO_MEMORY: &str = "Array buffer allocation failed";

pub(crate) fn install<S: Store>(outer: &Scope<'_, S>) -> Result<(), Halt> {
    let cx = outer.child();
    let proto = cx.object()?;
    cx.keep(kept::BUFFER, proto);
    let buffer = constructor(&cx, "ArrayBuffer", 1, construct::<S>, proto, &[built("isView", 1, is_view::<S>)])?;
    species(&cx, buffer)?;
    link(&cx, proto, buffer)?;
    getter(&cx, proto, "byteLength", byte_length::<S>)?;
    members(&cx, proto, &[built("slice", 2, slice::<S>)])?;
    getter(&cx, proto, "maxByteLength", max_byte_length::<S>)?;
    getter(&cx, proto, "resizable", resizable::<S>)?;
    let changing =
        [built("resize", 1, resize::<S>), built("transfer", 0, transfer::<false, S>), built("transferToFixedLength", 0, transfer::<true, S>)];
    members(&cx, proto, &changing)?;
    getter(&cx, proto, "detached", detached::<S>)?;
    cx.define(proto, Key::TO_STRING_TAG, cx.string("ArrayBuffer")?, Attrs::CONFIGURABLE)
}

pub(crate) fn getter<S: Store>(cx: &Scope<'_, S>, proto: Local, name: &str, function: NativeFn<S>) -> Result<(), Halt> {
    let getter = cx.function(&format!("get {name}"), 0, function)?;
    cx.define_accessor(proto, cx.key(name)?, getter, cx.undefined(), Attrs::CONFIGURABLE)
}

fn construct<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    if args.new_target().is_none() {
        return Err(cx.type_error("Constructor ArrayBuffer requires 'new'"));
    }
    let length = cx.to_integer(args.get(0))?;
    if length < 0.0 {
        return Err(cx.range_error(WRONG_LENGTH));
    }
    let maximum = wanted_maximum(cx, args.get(1), length)?;
    // What is too long for any buffer is refused only after this, also where `ToIndex` alone would refuse it.
    let buffer = create_from(cx, &args, kept::BUFFER, Class::ArrayBuffer, 1)?;
    if length > MOST {
        return Err(cx.range_error(WRONG_LENGTH));
    }
    if let Some(maximum) = maximum.filter(|&maximum| maximum > MOST_MAXIMUM) {
        // Below `MOST` the length, too, is looked at in pages, and first.
        let wrong = if maximum <= MOST && length > MOST_MAXIMUM { WRONG_LENGTH } else { WRONG_MAXIMUM };
        return Err(cx.range_error(wrong));
    }
    fill(cx, buffer, length as u64, maximum.map(|maximum| maximum as u64))?;
    Ok(buffer)
}

/// `GetArrayBufferMaxByteLengthOption`, and that it is no less than `length`.
pub(crate) fn wanted_maximum<S: Store>(cx: &Scope<'_, S>, options: Local, length: f64) -> Result<Option<f64>, Halt> {
    if !cx.is_object(options) {
        return Ok(None);
    }
    let maximum = cx.get_named(options, "maxByteLength")?;
    if cx.is_undefined(maximum) {
        return Ok(None);
    }
    let maximum = cx.to_integer(maximum)?;
    if maximum < length {
        return Err(cx.range_error(WRONG_MAXIMUM));
    }
    Ok(Some(maximum))
}

/// Gives a new buffer its bytes, all zero.
pub(crate) fn fill<S: Store>(cx: &Scope<'_, S>, buffer: Local, length: u64, maximum: Option<u64>) -> Result<(), Halt> {
    let Some(bytes) = cx.new_bytes(length, maximum)? else { return Err(cx.range_error(NO_MEMORY)) };
    cx.set_slot(buffer, 0, bytes);
    cx.charge(work(length as usize))
}

/// A view is a typed array or a `DataView`.
fn is_view<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let value = args.get(0);
    Ok(cx.boolean(cx.is_object(value) && (cx.class(value) == Class::DataView || cx.class(value).element_size().is_some())))
}

/// The bytes of `value`, which must be a buffer. `method` is the name an error gives the method.
fn bytes_of<'s, S: Store>(cx: &'s Scope<'_, S>, value: Local, method: &str) -> Out<'s> {
    if !cx.is_object(value) || cx.class(value) != Class::ArrayBuffer {
        return Err(wrong_receiver(cx, value, method));
    }
    cx.slot(value, 0)
}

fn detached_error<S: Store>(cx: &Scope<'_, S>, method: &str) -> Halt {
    cx.type_error(&format!("Cannot perform {method} on a detached ArrayBuffer"))
}

fn byte_length<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let bytes = bytes_of(cx, args.this(), "get ArrayBuffer.prototype.byteLength")?;
    Ok(cx.number(cx.bytes_info(bytes).length as f64))
}

fn max_byte_length<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let info = cx.bytes_info(bytes_of(cx, args.this(), "get ArrayBuffer.prototype.maxByteLength")?);
    Ok(cx.number(info.maximum.unwrap_or(info.length) as f64))
}

fn resizable<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let bytes = bytes_of(cx, args.this(), "get ArrayBuffer.prototype.resizable")?;
    Ok(cx.boolean(cx.bytes_info(bytes).maximum.is_some()))
}

fn detached<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let bytes = bytes_of(cx, args.this(), "get ArrayBuffer.prototype.detached")?;
    Ok(cx.boolean(cx.bytes_info(bytes).detached))
}

/// `SpeciesConstructor`, or `None` where that is the default.
pub(crate) fn species_constructor<'s, S: Store>(cx: &'s Scope<'_, S>, object: Local) -> Result<Option<Local<'s>>, Halt> {
    let constructor = cx.get(object, names::CONSTRUCTOR)?;
    if cx.is_undefined(constructor) {
        return Ok(None);
    }
    if !cx.is_object(constructor) {
        return Err(cx.type_error("The .constructor property is not an object"));
    }
    let species = cx.get(constructor, Key::SPECIES)?;
    if cx.is_nullish(species) {
        return Ok(None);
    }
    if !cx.is_constructor(species) {
        return Err(cx.type_error("object.constructor[Symbol.species] is not a constructor"));
    }
    Ok(Some(species))
}

fn slice<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    const NAME: &str = "ArrayBuffer.prototype.slice";
    let this = args.this();
    let from = bytes_of(cx, this, NAME)?;
    let info = cx.bytes_info(from);
    if info.detached {
        return Err(detached_error(cx, NAME));
    }
    let first = relative(cx, args.get(0), info.length)?;
    let count = relative_end(cx, args.get(1), info.length)?.saturating_sub(first);
    let (new, to) = match species_constructor(cx, this)? {
        Some(species) => {
            let new = cx.construct(species, &[cx.number(count as f64)])?;
            let to = bytes_of(cx, new, NAME)?;
            let info = cx.bytes_info(to);
            if info.detached {
                return Err(detached_error(cx, NAME));
            }
            if cx.same(new, this) {
                return Err(cx.type_error("ArrayBuffer subclass returned this from species constructor"));
            }
            if info.length < count {
                return Err(cx.type_error("Derived ArrayBuffer constructor created a buffer which was too small"));
            }
            (new, to)
        }
        None => {
            let new = cx.object_with(cx.at(kept::BUFFER), Class::ArrayBuffer, 1)?;
            fill(cx, new, count, None)?;
            (new, cx.slot(new, 0)?)
        }
    };
    let now = cx.bytes_info(from);
    if now.detached {
        return Err(detached_error(cx, NAME));
    }
    // What is still there of what was asked for.
    let count = count.min(now.length.saturating_sub(first));
    cx.charge(work(count as usize))?;
    if count > 0 && !cx.copy_bytes((from, first), (to, 0), count) {
        return Err(Halt::Unsupported("a slice of an ArrayBuffer that does not fit"));
    }
    Ok(new)
}

fn resize<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    const NAME: &str = "ArrayBuffer.prototype.resize";
    let this = args.this();
    let bytes = bytes_of(cx, this, NAME)?;
    if cx.bytes_info(bytes).maximum.is_none() {
        return Err(wrong_receiver(cx, this, NAME));
    }
    let length = cx.to_integer(args.get(0))?;
    let info = cx.bytes_info(bytes);
    if info.detached {
        return Err(detached_error(cx, NAME));
    }
    if !INDEX.contains(&length) || info.maximum.is_none_or(|maximum| length > maximum as f64) {
        return Err(cx.range_error(&format!("{NAME}: Invalid length parameter")));
    }
    let length = length as u64;
    cx.charge(work(length.abs_diff(info.length) as usize))?;
    if !cx.set_bytes_length(bytes, length)? {
        return Err(cx.range_error(NO_MEMORY));
    }
    Ok(cx.undefined())
}

/// `transfer`, or `transferToFixedLength` if `FIXED`.
fn transfer<'s, const FIXED: bool, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> Out<'s> {
    let name = if FIXED { "ArrayBuffer.prototype.transferToFixedLength" } else { "ArrayBuffer.prototype.transfer" };
    let bytes = bytes_of(cx, args.this(), name)?;
    let wanted = if cx.is_undefined(args.get(0)) { None } else { Some(cx.to_integer(args.get(0))?) };
    if wanted.is_some_and(|length| length < 0.0) {
        return Err(cx.range_error(WRONG_LENGTH));
    }
    if wanted.is_some_and(|length| length > MOST) {
        return Err(cx.range_error(&format!("{name}: Invalid length parameter")));
    }
    let info = cx.bytes_info(bytes);
    if info.detached {
        return Err(detached_error(cx, name));
    }
    if !cx.is_bytes_transferable(bytes) {
        return Err(cx.type_error(&format!("Cannot perform {name} on a non-transferable ArrayBuffer")));
    }
    let length = wanted.map_or(info.length, |length| length as u64);
    let maximum = if FIXED { None } else { info.maximum };
    if maximum.is_some_and(|maximum| length > maximum) {
        return Err(cx.range_error(WRONG_LENGTH));
    }
    cx.charge(work(length as usize))?;
    let new = cx.object_with(cx.at(kept::BUFFER), Class::ArrayBuffer, 1)?;
    let Some(moved) = cx.transfer_bytes(bytes, length, maximum)? else { return Err(cx.range_error(NO_MEMORY)) };
    cx.set_slot(new, 0, moved);
    Ok(new)
}
