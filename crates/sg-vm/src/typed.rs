//! The elements of typed arrays, and the numbers a `DataView` reads and writes.
//!
//! A typed array is an object of a class of its own kind with four slots, see [`slots`]; a `DataView` has the same. How
//! long it is depends on its buffer, which code of the program can shorten or give away while an argument is converted.
//! So nothing here takes a length from its caller: each access asks the bytes anew, and the store checks the place once
//! more.
use crate::convert::{number_to_string, string_to_number, to_int32};
use crate::interp::{primitive_number, Halt, Vm};
use crate::runtime::Descriptor;
use crate::scope::Scope;
use crate::store::{Class, Key, Store, Word};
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
    /// How many bytes an element of a typed array of this class has. `None` for a class that is no typed array.
    #[inline]
    pub fn element_size(self) -> Option<u32> {
        match self {
            Class::Uint8Array | Class::Int8Array | Class::Uint8ClampedArray => Some(1),
            Class::Uint16Array | Class::Int16Array | Class::Float16Array => Some(2),
            Class::Uint32Array | Class::Int32Array | Class::Float32Array => Some(4),
            Class::Float64Array => Some(8),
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

    /// Element `i` of a typed array of this class, if there is one.
    #[inline]
    pub(crate) fn load_element(&self, array: S::V, class: Class, i: u32) -> Option<S::V> {
        let size = class.element_size()?;
        let view = self.typed_view(array, size).filter(|view| u64::from(i) < view.length)?;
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
    /// `None` if they are not all there.
    #[inline(always)]
    pub(crate) fn read_as(&self, class: Class, bytes: S::V, at: u64, little: bool) -> Option<S::V> {
        // Any bits can be in a buffer, and a NaN's are the program's to choose: only the one NaN becomes a value.
        let float = |d: f64| S::V::number(if d.is_nan() { f64::NAN } else { d });
        Some(match class {
            Class::Uint8Array | Class::Uint8ClampedArray => S::V::int32(self.store.read_bytes::<1>(bytes, at)?[0].into()),
            Class::Int8Array => S::V::int32(i8::from_le_bytes(self.store.read_bytes(bytes, at)?).into()),
            Class::Uint16Array => S::V::int32(u16::from_le_bytes(self.read_ordered(bytes, at, little)?).into()),
            Class::Int16Array => S::V::int32(i16::from_le_bytes(self.read_ordered(bytes, at, little)?).into()),
            Class::Uint32Array => S::V::number(u32::from_le_bytes(self.read_ordered(bytes, at, little)?).into()),
            Class::Int32Array => S::V::int32(i32::from_le_bytes(self.read_ordered(bytes, at, little)?)),
            Class::Float16Array => float(from_half(u16::from_le_bytes(self.read_ordered(bytes, at, little)?))),
            Class::Float32Array => float(f32::from_le_bytes(self.read_ordered(bytes, at, little)?).into()),
            Class::Float64Array => float(f64::from_le_bytes(self.read_ordered(bytes, at, little)?)),
            _ => return None,
        })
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

    /// For a key that [`Vm::is_element_key`]: the element, if it is there. One that is no index never is: `-0`, `1.5`,
    /// and whole numbers from 2^32 - 1 on, which is longer than a store lets bytes be.
    #[inline]
    pub(crate) fn element_at(&self, array: S::V, key: Key) -> Option<S::V> {
        let Key::Index(i) = key else { return None };
        self.load_element(array, self.store.class(array), i)
    }

    /// For a key that [`Vm::is_element_key`]: `TypedArraySetElement`. The value is converted whether or not there is
    /// such an element, and only then is it looked for.
    pub(crate) fn put_element_at(&self, array: &Cell<S::V>, key: Key, value: &Cell<S::V>) -> Result<(), Halt> {
        let d = self.to_number(value)?;
        if let Key::Index(i) = key {
            self.save_element(array.get(), self.store.class(array.get()), i, d);
        }
        Ok(())
    }

    // ---- for the interpreter ----

    /// `object[key]` where that is an element of `object`'s own, or known not to be there. `None` where it must be looked
    /// for.
    #[inline]
    pub(crate) fn own_element(&self, object: S::V, key: S::V) -> Option<S::V> {
        let i = key.as_int32().filter(|&i| i >= 0 && object.is_object())? as u32;
        match self.store.class(object) {
            // Its element may be a parameter, which the stored value does not follow.
            Class::Arguments => None,
            // What is not there is `undefined`, whatever the prototype has.
            class if class.element_size().is_some() => Some(self.load_element(object, class, i).unwrap_or(S::V::undefined())),
            _ => self.store.own(object, Key::Index(i)).filter(|p| !p.attrs.accessor()).map(|p| p.value),
        }
    }

    /// `object[key] = value` for a primitive into a typed array: converting it runs no code, and a place that is not there
    /// is no error. `false`, and nothing is done, where it is something else.
    #[inline]
    pub(crate) fn save_primitive(&self, object: S::V, key: S::V, value: S::V) -> bool {
        let Some(i) = key.as_int32().filter(|&i| i >= 0 && object.is_object()) else { return false };
        let class = self.store.class(object);
        if class.element_size().is_none() {
            return false;
        }
        let Some(d) = primitive_number(&self.store, value) else { return false };
        self.save_element(object, class, i as u32, d);
        true
    }

    // ---- for the operations on properties: the key is one that [`Vm::is_element_key`] ----

    /// `[[Set]]` that has come to the typed array `o`. `true` if that was all; if not, it goes on at the receiver.
    pub(crate) fn set_element_on_way(&self, o: S::V, receiver: &Cell<S::V>, key: Key, value: &Cell<S::V>) -> Result<bool, Halt> {
        if o.bits() == receiver.get().bits() {
            self.put_element_at(receiver, key, value)?;
            return Ok(true);
        }
        Ok(self.element_at(o, key).is_none())
    }

    /// `CreateDataProperty`.
    pub(crate) fn create_element(&self, array: &Cell<S::V>, key: Key, value: &Cell<S::V>) -> Result<bool, Halt> {
        if self.element_at(array.get(), key).is_none() {
            return Ok(false);
        }
        self.put_element_at(array, key, value)?;
        Ok(true)
    }

    /// `[[DefineOwnProperty]]`.
    pub(crate) fn define_element(&self, array: &Cell<S::V>, key: Key, desc: &Descriptor<'_, S::V>) -> Result<bool, Halt> {
        let refused = [desc.configurable, desc.enumerable, desc.writable].contains(&Some(false));
        if self.element_at(array.get(), key).is_none() || refused || desc.is_accessor() {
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
