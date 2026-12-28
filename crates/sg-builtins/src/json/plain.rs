//! `JSON.stringify`'s pass over plain data.
use super::stringify::write_number;
use super::{push, STRINGIFY_DEPTH};
use sg_vm::{intrinsic, Class, Halt, Key, Kind, Store, Word};
use std::collections::HashSet;
use std::ops::Range;

pub(super) use reading::Reading;

/// What that pass may do: read, and be stopped. Its values are not rooted, so nothing here may allocate in the heap;
/// the pass has no other way to it.
mod reading {
    use super::super::stringify::{quote, write_key};
    use sg_vm::{Class, Halt, Key, Own, Scope, Store};

    pub struct Reading<'a, 'v, S: Store> {
        cx: &'a Scope<'v, S>,
    }

    impl<'a, 'v, S: Store> Reading<'a, 'v, S> {
        pub fn new(cx: &'a Scope<'v, S>) -> Self {
            Reading { cx }
        }

        pub fn charge(&self, units: u32) -> Result<(), Halt> {
            self.cx.charge(units)
        }

        pub fn intrinsic(&self, at: usize) -> S::V {
            self.cx.peek(self.cx.at(at))
        }

        pub fn class(&self, object: S::V) -> Class {
            self.cx.store().class(object)
        }

        pub fn callable(&self, object: S::V) -> bool {
            self.cx.store().callable(object).is_some()
        }

        pub fn proto(&self, object: S::V) -> S::V {
            self.cx.store().proto(object)
        }

        pub fn own(&self, object: S::V, key: Key) -> Option<Own<S::V>> {
            self.cx.store().own(object, key)
        }

        pub fn own_keys(&self, object: S::V, out: &mut Vec<Key>) {
            self.cx.store().own_keys(object, out);
        }

        pub fn length(&self, array: S::V) -> u32 {
            self.cx.store().length(array)
        }

        /// What a wrapper wraps.
        pub fn wrapped(&self, object: S::V) -> S::V {
            self.cx.store().slot(object, 0)
        }

        pub fn write_string(&self, out: &mut Vec<u16>, string: S::V, limit: usize) -> Result<(), Halt> {
            self.cx.store().with_string(string, |units| quote(out, units, limit, |n| self.charge(n)))
        }

        pub fn write_key(&self, out: &mut Vec<u16>, key: Key, limit: usize) -> Result<(), Halt> {
            write_key(out, self.cx.store(), key, limit, |n| self.charge(n))
        }
    }
}

/// Why the pass ended without a text.
#[derive(Debug, PartialEq)]
pub(super) enum Left {
    Halted(Halt),
    NotPlain,
}

impl From<Halt> for Left {
    fn from(halt: Halt) -> Self {
        Left::Halted(halt)
    }
}

/// A container the pass is in.
struct Under<V> {
    object: V,
    array: bool,
    /// An array's elements, or the part of `Pass::keys` that is an object's, from the next one on.
    left: Range<usize>,
    /// Where its keys begin.
    keys: usize,
    wrote: bool,
}

struct Pass<'r, 'a, 'v, S: Store> {
    read: &'r Reading<'a, 'v, S>,
    to_json: Key,
    limit: usize,
    under: Vec<Under<S::V>>,
    keys: Vec<Key>,
    out: Vec<u16>,
    /// The last two prototypes found to have no `toJSON`, themselves or above them: arrays and objects take turns in
    /// most values. Nothing changes while the pass runs.
    clean: [Option<S::V>; 2],
    /// The depth at which to look for a circle next.
    look: usize,
    deepest: usize,
    /// Whether there was a value of a kind that Chrome does not take past its depth limit.
    limited: bool,
}

/// `JSON.stringify(root)` when all of it is plain data: no getter, no `toJSON`, no wrapper that converts, no element
/// from a prototype. `None` is `undefined`. The text is the one the general way gives, since on such data that runs no code
/// of the program's and so reads the same properties in the same order. At anything else this answers `NotPlain`
/// and whoever called starts again from the beginning: nothing was done that a program could notice.
///
/// Its values are held without roots, so nothing in it may allocate in the heap. [`Reading`] is all it is given.
pub(super) fn plain<S: Store>(read: &Reading<'_, '_, S>, root: S::V, to_json: Key, limit: usize) -> Result<Option<Vec<u16>>, Left> {
    let mut pass = Pass { read, to_json, limit, under: Vec::new(), keys: Vec::new(), out: Vec::new(), clean: [None; 2], look: 64, deepest: 0, limited: false };
    if !pass.property(None, root)? {
        return Ok(None);
    }
    while let Some(under) = pass.under.last_mut() {
        let Some(at) = under.left.next() else {
            pass.out.push(u16::from(if under.array { b']' } else { b'}' }));
            pass.keys.truncate(under.keys);
            pass.under.pop();
            continue;
        };
        read.charge(1)?;
        let object = under.object;
        if under.array {
            let key = Key::Index(at as u32);
            let there = match read.own(object, key) {
                Some(own) if own.attrs.accessor() => return Err(Left::NotPlain),
                Some(own) => pass.property(None, own.value)?,
                None => {
                    pass.nothing_above(object, key)?;
                    false
                }
            };
            if !there {
                pass.begin(None)?;
                push(&mut pass.out, "null");
            }
        } else {
            let key = pass.keys[at];
            if matches!(key, Key::Symbol(_)) {
                continue;
            }
            let own = read.own(object, key).ok_or(Left::NotPlain)?;
            if !own.attrs.enumerable() {
                continue;
            }
            if own.attrs.accessor() {
                return Err(Left::NotPlain);
            }
            pass.limited |= matches!(key, Key::Index(_));
            pass.property(Some(key), own.value)?;
        }
        // Past the limit the general way gives the error, or whatever comes before it. Past the longest string too.
        if pass.limited && pass.deepest > STRINGIFY_DEPTH || pass.out.len() > limit {
            return Err(Left::NotPlain);
        }
    }
    // The loop does not look after a closing bracket, nor at a value that is no container.
    if pass.out.len() > limit {
        return Err(Left::NotPlain);
    }
    Ok(Some(pass.out))
}

impl<S: Store> Pass<'_, '_, '_, S> {
    /// Leaves unless nothing above `object` has `key`.
    fn nothing_above(&self, object: S::V, key: Key) -> Result<(), Left> {
        let mut proto = self.read.proto(object);
        while proto.is_object() {
            self.read.charge(1)?;
            // The store does not know a typed array's elements or a proxy's properties.
            let class = self.read.class(proto);
            if class == Class::Proxy || class.element_size().is_some() || self.read.own(proto, key).is_some() {
                return Err(Left::NotPlain);
            }
            proto = self.read.proto(proto);
        }
        Ok(())
    }

    /// The prototype of `object`. Leaves unless there is no `toJSON` anywhere.
    fn no_to_json(&mut self, object: S::V) -> Result<S::V, Left> {
        if self.read.own(object, self.to_json).is_some() {
            return Err(Left::NotPlain);
        }
        let proto = self.read.proto(object);
        if !self.clean.iter().flatten().any(|clean| clean.bits() == proto.bits()) {
            self.nothing_above(object, self.to_json)?;
            self.clean = [Some(proto), self.clean[0]];
        }
        Ok(proto)
    }

    /// The comma and an object's name, before a value.
    fn begin(&mut self, key: Option<Key>) -> Result<(), Halt> {
        if let Some(under) = self.under.last_mut() {
            if std::mem::replace(&mut under.wrote, true) {
                self.out.push(u16::from(b','));
            }
        }
        if let Some(key) = key {
            self.read.write_key(&mut self.out, key, self.limit)?;
            self.out.push(u16::from(b':'));
        }
        Ok(())
    }

    /// As the general way's `Writer::property`.
    fn property(&mut self, key: Option<Key>, value: S::V) -> Result<bool, Left> {
        match value.kind() {
            Kind::Undefined | Kind::Symbol => return Ok(false),
            Kind::Hole | Kind::BigInt => return Err(Left::NotPlain),
            Kind::Object => return self.object(key, value),
            _ => self.begin(key)?,
        }
        self.primitive(value)?;
        Ok(true)
    }

    fn primitive(&mut self, value: S::V) -> Result<(), Halt> {
        if value.kind() == Kind::String {
            return self.read.write_string(&mut self.out, value, self.limit);
        }
        if let Some(i) = value.as_int32() {
            write_number(&mut self.out, f64::from(i));
        } else if let Some(d) = value.as_f64() {
            write_number(&mut self.out, d);
        } else {
            push(&mut self.out, value.as_bool().map_or("null", |b| if b { "true" } else { "false" }));
        }
        Ok(())
    }

    fn object(&mut self, key: Option<Key>, object: S::V) -> Result<bool, Left> {
        let class = self.read.class(object);
        if class == Class::Proxy {
            return Err(Left::NotPlain);
        }
        let proto = self.no_to_json(object)?;
        if self.read.callable(object) {
            self.limited = true;
            return Ok(false);
        }
        let usual = match class {
            Class::Boolean => {
                self.begin(key)?;
                self.primitive(self.read.wrapped(object))?;
                return Ok(true);
            }
            Class::Array => intrinsic::ARRAY_PROTO,
            Class::Ordinary | Class::Error => intrinsic::OBJECT_PROTO,
            _ => return Err(Left::NotPlain),
        };
        self.limited |= class == Class::Error || proto.bits() != self.read.intrinsic(usual).bits();
        self.begin(key)?;
        let array = class == Class::Array;
        let keys = self.keys.len();
        let left = if array {
            let len = self.read.length(object) as usize;
            if len > self.limit / 2 {
                return Err(Left::NotPlain);
            }
            0..len
        } else {
            self.read.own_keys(object, &mut self.keys);
            keys..self.keys.len()
        };
        self.under.push(Under { object, array, left, keys, wrote: false });
        self.out.push(u16::from(if array { b'[' } else { b'{' }));
        self.deepest = self.deepest.max(self.under.len());
        if self.under.len() == self.look {
            self.look *= 2;
            self.no_circle()?;
        }
        Ok(true)
    }

    /// Leaves when a container is inside itself. A circle never ends, so the depth comes to the next look at it;
    /// looking only when the depth has doubled keeps the cost of a deep value in proportion to it.
    fn no_circle(&self) -> Result<(), Left> {
        self.read.charge(self.under.len() as u32)?;
        let mut have = HashSet::with_capacity(self.under.len());
        if self.under.iter().all(|under| have.insert(under.object.bits())) {
            Ok(())
        } else {
            Err(Left::NotPlain)
        }
    }
}
