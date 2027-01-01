//! A second chance for `o[k]` with a string key, after the four ways its own place in the code remembers.
//!
//! One place often meets many keys and many shapes: `seen[tag] = 1` over a list of tags, a lookup table read by a
//! computed name. Each pair is as simple as `o.name`, but four ways at the place cannot hold them, and every miss
//! went the whole long way. This table is shared by every such place of the engine. It is found by the object's
//! shape and the key's atom and holds what the store planned for `o.name` with that name on that shape, which the
//! store checks again at every use exactly as it does for `o.name`.
//!
//! A way is good while its shape is: the table is emptied whenever the ways of the places are
//! ([`Vm::clear_all_ics`]), which is when a shape was swept or a prototype changed. The table holds numbers only
//! and keeps no string and no shape alive. An atom's number is given to another string only once no live shape
//! holds it: a way to a property is used on a shape that holds the atom, so it cannot outlive it; a way that
//! says "not on this chain" stays true of the new string, which no shape of that chain holds either.
//!
//! Where nearly every access is of a pair not met before (a hundred thousand different keys), remembering is all
//! cost. The table keeps count: a way put in costs one, a way used pays two back, and when the count is spent it
//! rests for some thousand misses, during which these accesses go as they went without it.

use super::Vm;
use crate::store::{Key, PropIc, Store};
use sg_jit::{IC_OWN_INLINE, IC_OWN_OVERFLOW, IC_PROTO_DATA, IC_PROTO_MISSING, IC_TRANSITION_INLINE, IC_TRANSITION_OVERFLOW};
use std::cell::Cell;

/// A power of two. 512 ways of 24 bytes, twice: 24 KiB for an engine.
const WAYS: usize = 512;

#[derive(Clone, Copy, Default)]
struct Way {
    atom: u32,
    ic: PropIc,
}

pub(crate) struct KeyedWays {
    reads: Box<[Cell<Way>]>,
    writes: Box<[Cell<Way>]>,
    /// Whether any way was put in since the last emptying.
    used: Cell<bool>,
    /// What is left to spend on ways that may never be used.
    credit: Cell<i32>,
    /// How many misses it still sits out.
    resting: Cell<u32>,
}

const CREDIT: i32 = 256;
const MOST_CREDIT: i32 = 2048;
const REST: u32 = 4096;
const CREDIT_AFTER_REST: i32 = 64;

impl KeyedWays {
    pub(crate) fn new() -> Self {
        let empty = || (0..WAYS).map(|_| Cell::new(Way::default())).collect::<Vec<_>>().into_boxed_slice();
        KeyedWays { reads: empty(), writes: empty(), used: Cell::new(false), credit: Cell::new(CREDIT), resting: Cell::new(0) }
    }

    pub(crate) fn clear(&self) {
        if self.used.replace(false) {
            for way in self.reads.iter().chain(self.writes.iter()) {
                way.set(Way::default());
            }
        }
    }

    /// Whether to look and to remember at this miss of a place's own ways.
    #[inline(always)]
    pub(crate) fn awake(&self) -> bool {
        let resting = self.resting.get();
        if resting == 0 {
            return true;
        }
        self.resting.set(resting - 1);
        if resting == 1 {
            self.credit.set(CREDIT_AFTER_REST);
        }
        false
    }

    #[inline(always)]
    fn used_one(&self) {
        self.credit.set((self.credit.get() + 2).min(MOST_CREDIT));
    }

    fn put(&self, table: &[Cell<Way>], shape: u32, way: Way) {
        table[Self::place(shape, way.atom)].set(way);
        self.used.set(true);
        self.spent_one();
    }

    /// A look that found nothing and left nothing costs as much as one that left a way: an object kept as a
    /// dictionary, a key that is an index, a getter.
    pub(crate) fn spent_one(&self) {
        let credit = self.credit.get() - 1;
        self.credit.set(credit);
        if credit <= 0 {
            self.resting.set(REST);
        }
    }

    #[inline(always)]
    fn place(shape: u32, atom: u32) -> usize {
        (shape.wrapping_mul(0x9E37_79B1) ^ atom.wrapping_mul(0x85EB_CA6B)).rotate_left(9) as usize & (WAYS - 1)
    }
}

impl<S: Store> Vm<S> {
    /// The shape of `object` and the atom of `key`, where the object has a shape to plan by and the key is a
    /// string that names a property (not an index). Reading a string's atom runs no code of the program.
    #[inline(always)]
    fn keyed_pair(&self, object: S::V, key: &Cell<S::V>) -> Option<(u32, u32)> {
        let shape = self.store.object_shape(object);
        if shape == 0 {
            return None;
        }
        match self.store.string_key(key) {
            Ok(Key::Name(atom)) => Some((shape, atom)),
            _ => None,
        }
    }

    /// `object[key]` by a way remembered for this shape and key, if there is one and the store still agrees.
    #[inline(never)]
    pub(super) fn keyed_way_get(&self, object: S::V, key: &Cell<S::V>) -> Option<S::V> {
        let (shape, atom) = self.keyed_pair(object, key)?;
        let way = self.keyed_ways.reads[KeyedWays::place(shape, atom)].get();
        if way.atom != atom || way.ic.shape != shape || way.ic.kind == 0 {
            return None;
        }
        let found = self.store.ic_get(object, way.ic);
        if found.is_some() {
            self.keyed_ways.used_one();
        }
        found
    }

    /// Remembers how `object[key]` was just read, when it was read as simply as `object.name`.
    #[inline(never)]
    pub(super) fn keyed_way_note_get(&self, object: S::V, key: &Cell<S::V>) {
        let planned = self.keyed_pair(object, key).and_then(|(shape, atom)| Some((shape, atom, self.store.ic_plan_get(object, Key::Name(atom))?)));
        match planned {
            // Only the ways that read a value and call nothing.
            Some((shape, atom, ic)) if ic.shape == shape && matches!(ic.kind, IC_OWN_INLINE | IC_OWN_OVERFLOW | IC_PROTO_DATA | IC_PROTO_MISSING) => {
                self.keyed_ways.put(&self.keyed_ways.reads, shape, Way { atom, ic });
            }
            _ => self.keyed_ways.spent_one(),
        }
    }

    /// `object[key] = value` by a remembered way. True when it was written.
    #[inline(never)]
    pub(super) fn keyed_way_set(&self, object: S::V, key: &Cell<S::V>, value: S::V) -> bool {
        let Some((shape, atom)) = self.keyed_pair(object, key) else { return false };
        let way = self.keyed_ways.writes[KeyedWays::place(shape, atom)].get();
        let written = way.atom == atom && way.ic.shape == shape && way.ic.kind != 0 && self.store.ic_set(object, way.ic, value);
        if written {
            self.keyed_ways.used_one();
        }
        written
    }

    /// The shape and atom to remember a write under, taken before the write: it may change the shape.
    #[inline(never)]
    pub(super) fn keyed_way_before_set(&self, object: S::V, key: &Cell<S::V>) -> Option<(u32, u32)> {
        self.keyed_pair(object, key)
    }

    /// Remembers how the write just made from shape `from` went, when it was as simple as `object.name = value`:
    /// to a writable property of the object's own, or a new one added to it.
    #[inline(never)]
    pub(super) fn keyed_way_note_set(&self, object: S::V, (from, atom): (u32, u32)) {
        match self.store.ic_plan_set(object, from, Key::Name(atom)) {
            Some(ic) if ic.shape == from && matches!(ic.kind, IC_OWN_INLINE | IC_OWN_OVERFLOW | IC_TRANSITION_INLINE | IC_TRANSITION_OVERFLOW) => {
                self.keyed_ways.put(&self.keyed_ways.writes, from, Way { atom, ic });
            }
            _ => self.keyed_ways.spent_one(),
        }
    }
}
