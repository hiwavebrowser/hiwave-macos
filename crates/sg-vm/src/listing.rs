//! `for-in`, `Object.keys`, `Object.values`, `Object.assign` and property descriptors, for objects whose properties
//! can be listed without running a page's code (`Store::listing`).
#![forbid(unsafe_code)]

use crate::interp::{Halt, Vm};
use crate::registers::intrinsic;
use crate::scope::{Local, Scope};
use crate::store::{Attrs, Class, Key, Listed, ShapeNow, Store, Word};
use std::cell::Cell;

type R<T> = Result<T, Halt>;

/// The enumerable own properties an object had when it was asked, in order.
pub struct Listing {
    properties: Vec<(Key, u32)>,
    seen: ShapeNow,
}

impl Listing {
    pub fn keys(&self) -> impl Iterator<Item = Key> + '_ {
        self.properties.iter().map(|&(key, _)| key)
    }
}

impl<'v, S: Store> Scope<'v, S> {
    /// `None` when the object has to be asked key by key.
    pub fn listing(&self, object: Local, what: Listed) -> Option<Listing> {
        let mut properties = Vec::new();
        let seen = self.store().listing(self.peek(object), what, &mut properties)?;
        Some(Listing { properties, seen })
    }

    /// The value of property `place` of a listing made of `Listed::Values` or `Listed::Copy`, as it is now. `None`
    /// when the object's properties are not those of the listing any more.
    pub fn listed(&self, object: Local, listing: &Listing, place: usize) -> R<Option<Local<'_>>> {
        let raw = self.peek(object);
        if self.store().shape_now(raw) != Some(listing.seen) {
            return Ok(None);
        }
        self.root(self.store().listed_value(raw, listing.properties[place].1)).map(Some)
    }

    pub fn array_of_names(&self, listing: &Listing) -> R<Local<'_>> {
        self.charge(listing.properties.len() as u32)?;
        self.array_from(listing.properties.len(), |place| match listing.properties[place].0 {
            Key::Name(atom) => self.store().atom(atom),
            _ => unreachable!("a listing has names only"),
        })
    }

    /// `listing` must have been made of `object` with nothing in between.
    pub fn array_of_values(&self, object: Local, listing: &Listing) -> R<Local<'_>> {
        self.charge(listing.properties.len() as u32)?;
        self.array_from(listing.properties.len(), |place| self.store().listed_value(self.peek(object), listing.properties[place].1))
    }

    /// An array of what `value` answers for 0 to `count`. It is asked again after a collection may have moved things.
    fn array_from(&self, count: usize, value: impl Fn(usize) -> S::V) -> R<Local<'_>> {
        let values: Vec<Cell<S::V>> = (0..count).map(|place| Cell::new(value(place))).collect();
        if let Some(array) = self.store().packed_array(self.cell(self.at(intrinsic::ARRAY_PROTO))?, &values) {
            return self.root(array);
        }
        drop(values);
        let array = self.array()?;
        for place in 0..count {
            let each = self.child();
            each.define(array, Key::Index(place as u32), each.root(value(place))?, Attrs::DATA)?;
        }
        Ok(array)
    }

    /// The [`crate::DESCRIPTOR_FIELDS`] of `object`, `None` when reading them may run code or they may be inherited.
    pub fn descriptor_fields(&self, object: Local) -> R<Option<[Option<Local<'_>>; 6]>> {
        let object_proto = self.peek(self.at(intrinsic::OBJECT_PROTO));
        let Some(fields) = self.store().descriptor_fields(self.peek(object), object_proto) else { return Ok(None) };
        let mut rooted = [None; 6];
        for (to, field) in rooted.iter_mut().zip(fields) {
            *to = field.map(|value| self.root(value)).transpose()?;
        }
        Ok(Some(rooted))
    }
}

/// The slots of a `for-in` loop's state: the object, the array of names, how many of those were taken, whether a
/// proxy was asked for some, and the object's `ShapeNow` when all of them are its own, `undefined` twice otherwise.
const OBJECT: u8 = 0;
const NAMES: u8 = 1;
const TAKEN: u8 = 2;
const HAS_PROXY: u8 = 3;
const SHAPE: u8 = 4;
const SWEEPS: u8 = 5;

impl<S: Store> Vm<S> {
    /// The state of a loop over an object that lists its own names and inherits none; `undefined` if it has none.
    pub(crate) fn plain_for_in(&self, cx: &Scope<'_, S>, object: Local) -> R<Option<S::V>> {
        if !self.store.inherits_no_names(cx.peek(object)) {
            return Ok(None);
        }
        let Some(listing) = cx.listing(object, Listed::Names) else { return Ok(None) };
        if listing.properties.is_empty() {
            return Ok(Some(S::V::undefined()));
        }
        let names = cx.array_of_names(&listing)?;
        self.for_in_state(cx, object, names, false, Some(listing.seen)).map(Some)
    }

    pub(crate) fn for_in_state(&self, cx: &Scope<'_, S>, object: Local, names: Local, has_proxy: bool, seen: Option<ShapeNow>) -> R<S::V> {
        let state = cx.object_with(cx.null(), Class::Ordinary, 6)?;
        let state = cx.peek(state);
        let number = |n: Option<i32>| n.map_or(S::V::undefined(), S::V::int32);
        self.store.set_slot(state, OBJECT, cx.peek(object));
        self.store.set_slot(state, NAMES, cx.peek(names));
        self.store.set_slot(state, TAKEN, S::V::int32(0));
        self.store.set_slot(state, HAS_PROXY, S::V::bool(has_proxy));
        self.store.set_slot(state, SHAPE, number(seen.map(|seen| seen.shape)));
        self.store.set_slot(state, SWEEPS, number(seen.map(|seen| seen.sweeps)));
        Ok(state)
    }

    /// The next name while the object has the properties it had at the start: then it is there still. `None` when the
    /// object has to be asked, and at the end.
    #[inline]
    pub(crate) fn plain_for_in_next(&self, state: S::V) -> R<Option<S::V>> {
        let number = |slot| self.store.slot(state, slot).as_int32();
        let (Some(shape), Some(sweeps), Some(taken)) = (number(SHAPE), number(SWEEPS), number(TAKEN)) else { return Ok(None) };
        if self.store.shape_now(self.store.slot(state, OBJECT)) != Some(ShapeNow { shape, sweeps }) {
            return Ok(None);
        }
        let Some(name) = self.store.ic_get_elem(self.store.slot(state, NAMES), taken as u32) else { return Ok(None) };
        self.store.set_slot(state, TAKEN, S::V::int32(taken + 1));
        self.charge(1)?;
        Ok(Some(name))
    }
}
