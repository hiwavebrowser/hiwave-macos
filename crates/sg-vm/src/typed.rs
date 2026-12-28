//! The elements of typed arrays, and the numbers a `DataView` reads and writes.
//!
//! A typed array is an object of a class of its own kind with four slots, see [`slots`]; a `DataView` has the same. How
//! long it is depends on its buffer, which code of the program can shorten or give away while an argument is converted.
//! So nothing here takes a length from its caller: each access asks the bytes anew, and the store checks the place once
//! more.
use crate::convert::{number_to_string, string_to_number, to_int32};
use crate::interp::{primitive_number, Failure, Halt, Hint, Vm};
use crate::runtime::Descriptor;
use crate::scope::{Local, Scope};
use crate::intrinsic;
use crate::store::{Class, ErrorKind, Key, Kind, OutOfMemory, Store, Word};
use std::cell::Cell;

/// A typed array's slots.
pub mod slots {
    /// What [`crate::Store::new_bytes`] made.
    pub const BYTES: u8 = 0;
    /// The `ArrayBuffer` of these bytes, or `undefined` until somebody asks for it.
    pub const BUFFER: u8 = 1;
    /// Where the first element starts, in bytes.
    pub const OFFSET: u8 = 2;
    /// How many elements there are, or `undefined` if that follows the buffer's length.
    pub const LENGTH: u8 = 3;
}

/// Where a typed array's elements are now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    /// The first one's place, in bytes.
    pub offset: u64,
    /// How many there are.
    pub length: u64,
}

impl Class {
    /// Whether this class is a BigInt typed array (`BigInt64Array` or `BigUint64Array`).
    #[inline]
    pub const fn is_bigint_typed(self) -> bool {
        matches!(self, Class::BigInt64Array | Class::BigUint64Array)
    }

    /// How many bytes an element of a typed array of this class has. `None` for a class that is no typed array.
    #[inline]
    pub fn element_size(self) -> Option<u32> {
        match self {
            Class::Uint8Array | Class::Int8Array | Class::Uint8ClampedArray => Some(1),
            Class::Uint16Array | Class::Int16Array | Class::Float16Array => Some(2),
            Class::Uint32Array | Class::Int32Array | Class::Float32Array => Some(4),
            Class::Float64Array | Class::BigInt64Array | Class::BigUint64Array => Some(8),
            _ => None,
        }
    }
}

/// The number in a slot; 0 for what is none, which the library never puts there.
fn count<V: Word>(v: V) -> u64 {
    v.as_int32().map_or_else(|| v.as_f64().unwrap_or(0.0) as u64, |i| u64::try_from(i).unwrap_or(0))
}

/// Whether a string is what `String` makes of the number it stands for, or `-0`: a typed array takes such a name for
/// an element's, there or not. One that is an array index is a [`Key::Index`] and does not come here.
fn is_number_text(units: &[u16]) -> bool {
    // Every such text starts with one of these: digits, `-`, `Infinity`, `NaN`.
    let Some(b'0'..=b'9' | b'-' | b'I' | b'N') = units.first().and_then(|&unit| u8::try_from(unit).ok()) else { return false };
    units.iter().copied().eq("-0".encode_utf16()) || number_to_string(string_to_number(units)).encode_utf16().eq(units.iter().copied())
}

/// The value of a half: 1 bit of sign, 5 of exponent, 10 of fraction.
fn from_half(bits: u16) -> f64 {
    let fraction = f64::from(bits & 0x3FF);
    let size = match bits >> 10 & 0x1F {
        0 => fraction / 16_777_216.0,
        31 if fraction == 0.0 => f64::INFINITY,
        31 => f64::NAN,
        exponent => (1024.0 + fraction) * 2f64.powi(i32::from(exponent) - 25),
    };
    if bits >> 15 == 0 {
        size
    } else {
        -size
    }
}

/// The nearest half, the even one of two that are as near. In one step: by way of an `f32` it would be rounded twice.
fn to_half(d: f64) -> u16 {
    if d.is_nan() {
        return 0x7E00;
    }
    let (sign, size) = (u16::from(d.is_sign_negative()) << 15, d.abs());
    // Half way from the largest half to the one there would be next.
    if size >= 65_520.0 {
        return sign | 0x7C00;
    }
    // Below 2^-14 the halves are 2^-24 apart. Above they are 1024 to a power of two. Scaling by one is exact.
    let exponent = ((size.to_bits() >> 52) as i32 - 1023).max(-14);
    let steps = (size * 2f64.powi(10 - exponent)).round_ties_even() as u16;
    // `steps` has the 1024 that is not written when the number is a normal one. A carry goes into the exponent.
    sign | ((exponent + 14) as u16 * 1024 + steps)
}

impl<S: Store> Vm<S> {
    /// Where the elements of a typed array are, each `size` bytes. `None` if its buffer is detached, or too short now
    /// for where the array starts or for its fixed length.
    #[inline]
    pub(crate) fn typed_view(&self, array: S::V, size: u32) -> Option<View> {
        let info = self.store.bytes_info(self.store.slot(array, slots::BYTES));
        let offset = count(self.store.slot(array, slots::OFFSET));
        let room = info.length.checked_sub(offset).filter(|_| !info.detached)?;
        let most = room / u64::from(size);
        let length = self.store.slot(array, slots::LENGTH);
        if length.is_undefined() {
            return Some(View { offset, length: most });
        }
        Some(View { offset, length: count(length) }).filter(|view| view.length <= most)
    }

    /// Converts `value` via `ToBigInt`.
    pub(crate) fn to_bigint(&self, value: &Cell<S::V>) -> Result<S::V, Halt> {
        let p = self.to_primitive(value, Hint::Number)?;
        match p.kind() {
            Kind::BigInt => Ok(p),
            Kind::Bool => self
                .store
                .new_bigint(false, if p.as_bool() == Some(true) { &[1] } else { &[] })
                .map_err(OutOfMemory::halt),
            Kind::String => match self.parse_bigint(p)? {
                Some(bi) => self.new_bigint(Ok(bi)),
                None => Err(self.error(ErrorKind::Syntax, "Cannot convert string to a BigInt")),
            },
            _ => Err(self.error(ErrorKind::Type, "Cannot convert value to a BigInt")),
        }
    }

    /// Extracts the low 64 bits (two's complement, modulo 2^64) of a BigInt value.
    #[inline]
    pub(crate) fn bigint_to_bits(&self, bigint: S::V) -> u64 {
        self.store.with_bigint(bigint, |neg, limbs| {
            let low = limbs.first().copied().unwrap_or(0);
            if neg { low.wrapping_neg() } else { low }
        })
    }

    /// Converts `value` via `ToBigInt` and truncates modulo 2^64 (`ToBigInt64` / `ToBigUint64`).
    pub(crate) fn to_bigint_bits(&self, value: &Cell<S::V>) -> Result<u64, Halt> {
        let bi = self.to_bigint(value)?;
        Ok(self.bigint_to_bits(bi))
    }

    /// Constructs a signed (`BigInt64Array`) or unsigned (`BigUint64Array`) BigInt from 64 raw bits.
    pub(crate) fn bits_to_bigint(&self, class: Class, bits: u64) -> Result<S::V, Halt> {
        let (neg, mag) = match class {
            Class::BigInt64Array => {
                let signed = bits as i64;
                (signed < 0, signed.unsigned_abs())
            }
            _ => (false, bits),
        };
        let limbs = if mag == 0 { &[][..] } else { &[mag][..] };
        self.store.new_bigint(neg, limbs).map_err(OutOfMemory::halt)
    }

    /// Reads 64 raw bits for element `i` of a BigInt typed array without allocating.
    #[inline]
    pub(crate) fn load_bigint_bits(&self, array: S::V, class: Class, i: u32) -> Option<u64> {
        let size = class.element_size()?;
        let view = self.typed_view(array, size).filter(|view| u64::from(i) < view.length)?;
        let bytes = self.store.slot(array, slots::BYTES);
        Some(u64::from_le_bytes(self.read_ordered::<8>(bytes, view.offset + u64::from(i) * 8, true)?))
    }

    /// Writes 64 raw bits for element `i` of a BigInt typed array.
    #[inline]
    pub(crate) fn save_bigint_bits(&self, array: S::V, class: Class, i: u32, bits: u64) {
        let Some(size) = class.element_size() else { return };
        let Some(view) = self.typed_view(array, size).filter(|view| u64::from(i) < view.length) else { return };
        let bytes = self.store.slot(array, slots::BYTES);
        let done = self.write_ordered(bytes, view.offset + u64::from(i) * 8, bits.to_le_bytes(), true);
        debug_assert!(done, "an element inside the view is inside the bytes");
    }

    /// Element `i` of a typed array of this class, if there is one.
    #[inline]
    pub(crate) fn load_element(&self, array: S::V, class: Class, i: u32) -> Result<Option<S::V>, Halt> {
        let Some(size) = class.element_size() else { return Ok(None) };
        let Some(view) = self.typed_view(array, size).filter(|view| u64::from(i) < view.length) else { return Ok(None) };
        self.read_as(class, self.store.slot(array, slots::BYTES), view.offset + u64::from(i) * u64::from(size), true)
    }

    /// Stores `d` as element `i`, in the array's own kind of number. Does nothing if there is no such element.
    #[inline]
    pub(crate) fn save_element(&self, array: S::V, class: Class, i: u32, d: f64) {
        let Some(size) = class.element_size() else { return };
        let Some(view) = self.typed_view(array, size).filter(|view| u64::from(i) < view.length) else { return };
        let done = self.write_as(class, self.store.slot(array, slots::BYTES), view.offset + u64::from(i) * u64::from(size), d, true);
        debug_assert!(done, "an element inside the view is inside the bytes");
    }

    /// The bytes from `at` on as an element of a typed array of this class; `little` says that the lowest is first.
    /// `Ok(None)` if they are not all there.
    #[inline(always)]
    pub(crate) fn read_as(&self, class: Class, bytes: S::V, at: u64, little: bool) -> Result<Option<S::V>, Halt> {
        if class.is_bigint_typed() {
            let Some(raw) = self.read_ordered::<8>(bytes, at, little) else { return Ok(None) };
            return self.bits_to_bigint(class, u64::from_le_bytes(raw)).map(Some);
        }
        // Any bits can be in a buffer, and a NaN's are the program's to choose: only the one NaN becomes a value.
        let float = |d: f64| S::V::number(if d.is_nan() { f64::NAN } else { d });
        let Some(val) = (match class {
            Class::Uint8Array | Class::Uint8ClampedArray => self.store.read_bytes::<1>(bytes, at).map(|b| S::V::int32(b[0].into())),
            Class::Int8Array => self.store.read_bytes(bytes, at).map(|b| S::V::int32(i8::from_le_bytes(b).into())),
            Class::Uint16Array => self.read_ordered(bytes, at, little).map(|b| S::V::int32(u16::from_le_bytes(b).into())),
            Class::Int16Array => self.read_ordered(bytes, at, little).map(|b| S::V::int32(i16::from_le_bytes(b).into())),
            Class::Uint32Array => self.read_ordered(bytes, at, little).map(|b| S::V::number(u32::from_le_bytes(b).into())),
            Class::Int32Array => self.read_ordered(bytes, at, little).map(|b| S::V::int32(i32::from_le_bytes(b))),
            Class::Float16Array => self.read_ordered(bytes, at, little).map(|b| float(from_half(u16::from_le_bytes(b)))),
            Class::Float32Array => self.read_ordered(bytes, at, little).map(|b| float(f32::from_le_bytes(b).into())),
            Class::Float64Array => self.read_ordered(bytes, at, little).map(|b| float(f64::from_le_bytes(b))),
            _ => None,
        }) else {
            return Ok(None);
        };
        Ok(Some(val))
    }

    /// Stores `bits` as a 64-bit integer at `at`. `false` if not all bytes are there.
    #[inline(always)]
    pub(crate) fn write_bigint_as(&self, bytes: S::V, at: u64, bits: u64, little: bool) -> bool {
        self.write_ordered(bytes, at, bits.to_le_bytes(), little)
    }

    /// Stores `d` as [`Vm::read_as`] reads it. `false`, and nothing is stored, if not all of its bytes are there.
    #[inline(always)]
    pub(crate) fn write_as(&self, class: Class, bytes: S::V, at: u64, d: f64, little: bool) -> bool {
        // Of an integer's bits the low ones stay, which is what `ToUint8` and the others say.
        match class {
            Class::Uint8Array | Class::Int8Array => self.store.write_bytes(bytes, at, [to_int32(d) as u8]),
            // `as` keeps to the range and makes 0 of NaN.
            Class::Uint8ClampedArray => self.store.write_bytes(bytes, at, [d.round_ties_even() as u8]),
            Class::Uint16Array | Class::Int16Array => self.write_ordered(bytes, at, (to_int32(d) as u16).to_le_bytes(), little),
            Class::Uint32Array | Class::Int32Array => self.write_ordered(bytes, at, to_int32(d).to_le_bytes(), little),
            Class::Float16Array => self.write_ordered(bytes, at, to_half(d).to_le_bytes(), little),
            Class::Float32Array => self.write_ordered(bytes, at, (if d.is_nan() { f32::NAN } else { d as f32 }).to_le_bytes(), little),
            Class::Float64Array => self.write_ordered(bytes, at, (if d.is_nan() { f64::NAN } else { d }).to_le_bytes(), little),
            _ => false,
        }
    }

    /// `N` bytes, the lowest first.
    #[inline(always)]
    fn read_ordered<const N: usize>(&self, bytes: S::V, at: u64, little: bool) -> Option<[u8; N]> {
        let mut read = self.store.read_bytes::<N>(bytes, at)?;
        if !little {
            read.reverse();
        }
        Some(read)
    }

    #[inline(always)]
    fn write_ordered<const N: usize>(&self, bytes: S::V, at: u64, mut write: [u8; N], little: bool) -> bool {
        if !little {
            write.reverse();
        }
        self.store.write_bytes(bytes, at, write)
    }

    /// An array's `length = value`.
    pub(crate) fn set_array_length(&self, array: &Cell<S::V>, value: &Cell<S::V>) -> Result<bool, Halt> {
        let plain = self.store.proto(array.get()).bits() == self.store.registers()[intrinsic::ARRAY_PROTO].get().bits();
        let refuse = |kind, why: &str| {
            if plain {
                self.error(kind, &format!("Failed to set the 'length' property on 'Array': {why}"))
            } else {
                self.unworded(kind, why)
            }
        };
        let to_len_number = |value: &Cell<S::V>| -> Result<f64, Halt> {
            let v = match self.primitive_of(value, Hint::Number)? {
                Some(v) => v,
                None => return Err(self.unworded(ErrorKind::Type, "no primitive for an array's length")),
            };
            match primitive_number(&self.store, v) {
                Some(d) => Ok(d),
                None if v.kind() == Kind::BigInt => Err(refuse(ErrorKind::Type, "Cannot convert a BigInt value to a number")),
                None => Err(refuse(ErrorKind::Type, "Cannot convert a Symbol value to a number")),
            }
        };
        // ECMA-262 §10.4.2.4 ArraySetLength: ToUint32(value) then ToNumber(value).
        let first = to_len_number(value)?;
        let length = to_int32(first) as u32;
        let number = if value.get().is_object() { to_len_number(value)? } else { first };
        if f64::from(length) != number {
            return Err(refuse(ErrorKind::Range, "Invalid array length"));
        }
        let a = array.get();
        if length == self.store.length(a) {
            return Ok(true);
        }
        if !self.store.length_writable(a) {
            return Ok(false);
        }
        let stop = self.store.last_fixed_index(a, length).map_or(length, |i| i + 1);
        self.store.set_length(a, stop);
        Ok(stop == length)
    }

    /// Whether an object of this class is a typed array and `key` stands for one of its elements, there or not. No such
    /// key is ever looked up among the array's properties, nor in its prototype.
    #[inline]
    pub(crate) fn is_element_key(&self, class: Class, key: Key) -> bool {
        class.element_size().is_some()
            && match key {
                Key::Index(_) => true,
                Key::Name(atom) => self.store.with_string(self.store.atom(atom), is_number_text),
                Key::Symbol(_) | Key::Private(_) => false,
            }
    }

    /// Whether `key` names an in-bounds element of `array` (no allocation).
    #[inline]
    pub(crate) fn has_element_at(&self, array: S::V, key: Key) -> bool {
        let Key::Index(i) = key else { return false };
        let Some(size) = self.store.class(array).element_size() else { return false };
        self.typed_view(array, size).is_some_and(|view| u64::from(i) < view.length)
    }

    /// For a key that [`Vm::is_element_key`]: the element, if it is there. One that is no index never is: `-0`, `1.5`,
    /// and whole numbers from 2^32 - 1 on, which is longer than a store lets bytes be.
    #[inline]
    pub(crate) fn element_at(&self, array: S::V, key: Key) -> Result<Option<S::V>, Halt> {
        let Key::Index(i) = key else { return Ok(None) };
        self.load_element(array, self.store.class(array), i)
    }

    /// For a key that [`Vm::is_element_key`]: `TypedArraySetElement`. The value is converted whether or not there is
    /// such an element, and only then is it looked for.
    pub(crate) fn put_element_at(&self, array: &Cell<S::V>, key: Key, value: &Cell<S::V>) -> Result<(), Halt> {
        let class = self.store.class(array.get());
        if class.is_bigint_typed() {
            let bits = self.to_bigint_bits(value)?;
            if let Key::Index(i) = key {
                self.save_bigint_bits(array.get(), class, i, bits);
            }
            return Ok(());
        }
        let d = self.to_number(value)?;
        if let Key::Index(i) = key {
            self.save_element(array.get(), class, i, d);
        }
        Ok(())
    }

    /// Converts a non-negative integer-valued `Int32` or `Double` (`< u32::MAX`) to an array/element index without allocating.
    #[inline]
    fn element_index(key: S::V) -> Option<u32> {
        if let Some(i) = key.as_int32() {
            return (i >= 0).then_some(i as u32);
        }
        if let Some(d) = key.as_f64() {
            if d >= 0.0 && d < 4_294_967_295.0 && d.fract() == 0.0 {
                return Some(d as u32);
            }
        }
        None
    }

    // ---- for the interpreter ----

    /// `object[key]` where that is an element of `object`'s own, or known not to be there. `None` where it must be looked
    /// for.
    #[inline]
    pub(crate) fn own_element(&self, object: S::V, key: S::V) -> Option<S::V> {
        if !object.is_object() {
            return None;
        }
        let i = Self::element_index(key)?;
        match self.store.class(object) {
            // Its element may be a parameter, which the stored value does not follow.
            Class::Arguments => None,
            // BigInt typed arrays allocate on read, so fall back to the rooted get path.
            class if class.is_bigint_typed() => None,
            // What is not there is `undefined`, whatever the prototype has.
            class if class.element_size().is_some() => Some(self.load_element(object, class, i).ok().flatten().unwrap_or(S::V::undefined())),
            _ => self.store.own(object, Key::Index(i)).filter(|p| !p.attrs.accessor()).map(|p| p.value),
        }
    }

    /// `object[key] = value` for a primitive into a typed array: converting it runs no code, and a place that is not there
    /// is no error. `false`, and nothing is done, where it is something else.
    #[inline]
    pub(crate) fn save_primitive(&self, object: S::V, key: S::V, value: S::V) -> bool {
        if !object.is_object() {
            return false;
        }
        let Some(i) = Self::element_index(key) else { return false };
        let class = self.store.class(object);
        if class.element_size().is_none() || class.is_bigint_typed() {
            return false;
        }
        let Some(d) = primitive_number(&self.store, value) else { return false };
        self.save_element(object, class, i, d);
        true
    }

    // ---- for the operations on properties: the key is one that [`Vm::is_element_key`] ----

    /// `[[Set]]` that has come to the typed array `o`. `true` if that was all; if not, it goes on at the receiver.
    pub(crate) fn set_element_on_way(&self, o: S::V, receiver: &Cell<S::V>, key: Key, value: &Cell<S::V>) -> Result<bool, Halt> {
        if o.bits() == receiver.get().bits() {
            self.put_element_at(receiver, key, value)?;
            return Ok(true);
        }
        Ok(!self.has_element_at(o, key))
    }

    /// `CreateDataProperty`.
    pub(crate) fn create_element(&self, array: &Cell<S::V>, key: Key, value: &Cell<S::V>) -> Result<bool, Halt> {
        if !self.has_element_at(array.get(), key) {
            return Ok(false);
        }
        self.put_element_at(array, key, value)?;
        Ok(true)
    }

    /// `[[DefineOwnProperty]]`.
    pub(crate) fn define_element(&self, array: &Cell<S::V>, key: Key, desc: &Descriptor<'_, S::V>) -> Result<bool, Halt> {
        let refused = [desc.configurable, desc.enumerable, desc.writable].contains(&Some(false));
        if !self.has_element_at(array.get(), key) || refused || desc.is_accessor() {
            return Ok(false);
        }
        if let Some(value) = desc.value {
            self.put_element_at(array, key, value)?;
        }
        Ok(true)
    }

    /// `[[OwnPropertyKeys]]`: the elements, and then what else there is.
    pub(crate) fn typed_keys(&self, array: S::V, size: u32, keys: &mut Vec<Key>) -> Result<(), Halt> {
        let length = self.typed_view(array, size).map_or(0, |view| view.length);
        // A list of this many takes gigabytes: far more than the bytes themselves.
        if length > 1 << 26 {
            return Err(Halt::Unsupported("listing the elements of so long a typed array"));
        }
        Scope::open(self).charge(length as u32)?;
        keys.extend((0..length as u32).map(Key::Index));
        let mut stored = Vec::new();
        self.store.own_keys(array, &mut stored);
        keys.extend(stored);
        Ok(())
    }
}

impl<S: Store> Scope<'_, S> {
    /// Element `i` of a BigInt typed array as raw 64 bits (no allocation).
    pub fn bigint_bits_at(&self, array: Local, i: u32) -> Option<u64> {
        let array = self.peek(array);
        self.vm().load_bigint_bits(array, self.store().class(array), i)
    }

    /// Stores raw 64 bits as element `i` of a BigInt typed array.
    pub fn put_bigint_bits(&self, array: Local, i: u32, bits: u64) {
        let array = self.peek(array);
        self.vm().save_bigint_bits(array, self.store().class(array), i, bits);
    }

    /// Converts `value` via `ToBigInt` and returns its low 64 bits modulo 2^64.
    pub fn to_bigint_bits(&self, value: Local) -> Result<u64, Halt> {
        self.vm().to_bigint_bits(self.cell(value)?)
    }

    /// Extracts low 64 bits of an existing BigInt value.
    pub fn bigint_to_bits(&self, value: Local) -> u64 {
        self.vm().bigint_to_bits(self.peek(value))
    }

    /// Converts raw 64 bits into a signed (`BigInt64Array`) or unsigned (`BigUint64Array`) BigInt.
    pub fn bits_to_bigint(&self, class: Class, bits: u64) -> Result<Local<'_>, Halt> {
        let v = self.vm().bits_to_bigint(class, bits)?;
        self.root(v)
    }

    /// Stores 64 raw bits at `at` in `bytes`.
    pub fn write_bigint_as(&self, bytes: Local, at: u64, bits: u64, little: bool) -> bool {
        self.vm().write_bigint_as(self.peek(bytes), at, bits, little)
    }

    /// Converts and stores `value` as element `i` of `array` (both numeric and BigInt typed arrays).
    pub fn put_typed_element(&self, array: Local, i: u32, value: Local) -> Result<(), Halt> {
        if self.class(array).is_bigint_typed() {
            let bits = self.to_bigint_bits(value)?;
            self.put_bigint_bits(array, i, bits);
        } else {
            let d = self.to_number(value)?;
            self.put_number(array, i, d);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{from_half, is_number_text, to_half};

    #[test]
    fn every_half_comes_back_and_what_lies_between_goes_to_the_nearer() {
        for bits in 0..=u16::MAX {
            let d = from_half(bits);
            if d.is_nan() {
                assert_eq!(to_half(d), 0x7E00);
                continue;
            }
            assert_eq!(to_half(d), bits, "{d}");
            // The next one outwards, but not from the largest or infinity.
            if bits & 0x7FFF >= 0x7BFF {
                continue;
            }
            let next = from_half(bits + 1);
            let middle = (d + next) / 2.0;
            let even = if bits & 1 == 0 { bits } else { bits + 1 };
            assert_eq!(to_half(middle), even, "{middle}");
            let (inwards, outwards) = (f64::from_bits(middle.to_bits() - 1), f64::from_bits(middle.to_bits() + 1));
            assert_eq!((to_half(inwards), to_half(outwards)), (bits, bits + 1), "{middle}");
        }
        assert_eq!((to_half(65_519.999), to_half(65_520.0), to_half(-1e300)), (0x7BFF, 0x7C00, 0xFC00));
        assert_eq!((to_half(5e-324), to_half(-5e-324)), (0, 0x8000));
    }

    #[test]
    fn names_that_are_numbers() {
        let is = |text: &str| is_number_text(&text.encode_utf16().collect::<Vec<_>>());
        for text in ["-0", "-1", "1.5", "NaN", "Infinity", "-Infinity", "4294967295", "1e+21", "1e-7", "0.1"] {
            assert!(is(text), "{text}");
        }
        for text in ["", "-", "00", "01", "+1", "1e3", "1e21", "0.0", " 1", "1 ", "0x1", "length", "Name", "I", "-00", "9007199254740993", ".5"] {
            assert!(!is(text), "{text}");
        }
    }
}
