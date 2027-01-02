//! `+` on values that are not both numbers, and the room in which two texts are put together.
use crate::interp::{Failure, Halt, Hint, Vm};
use crate::numeric::Operator;
use crate::scope::Scope;
use crate::store::{ErrorKind, Kind, OutOfMemory, Store, Word};
use std::cell::Cell;

type R<T> = Result<T, Halt>;

/// The most units `Vm::joined` keeps room for between two additions.
const MOST_KEPT: usize = 1 << 16;

impl<S: Store> Vm<S> {
    /// The text of a primitive that is no string. In line: `a + i` in a loop pays for the call.
    #[inline(always)]
    fn written(&self, v: &Cell<S::V>) -> R<Option<Vec<u16>>> {
        if v.get().kind() == Kind::String { Ok(None) } else { self.to_units(v).map(Some) }
    }

    /// `+` when either side is a string or an object.
    #[inline(never)]
    pub(crate) fn add_values(&self, a: S::V, b: S::V) -> R<S::V> {
        if a.kind() == Kind::String && b.kind() == Kind::String {
            let x = self.store.with_string(a, <[u16]>::len);
            let y = self.store.with_string(b, <[u16]>::len);
            if x == 0 {
                self.charge(1)?;
                return Ok(b);
            }
            if y == 0 {
                self.charge(1)?;
                return Ok(a);
            }
            if !crate::convert::string_fits(x.checked_add(y)) {
                return Err(self.error(ErrorKind::Range, "Invalid string length"));
            }
            self.charge(1 + ((x + y) >> 6) as u32)?;
            let cx = Scope::open(self);
            let (ra, rb) = (cx.cell(cx.root(a)?)?, cx.cell(cx.root(b)?)?);
            return self.store.concat_strings(ra, rb).map_err(OutOfMemory::halt);
        }
        let cx = Scope::open(self);
        let (a, b) = (cx.cell(cx.root(a)?)?, cx.cell(cx.root(b)?)?);
        if a.get().is_object() {
            a.set(self.to_primitive(a, Hint::Default)?);
        }
        if b.get().is_object() {
            b.set(self.to_primitive(b, Hint::Default)?);
        }
        if a.get().kind() != Kind::String && b.get().kind() != Kind::String {
            return self.arithmetic(Operator::Add, a.get(), b.get());
        }
        // Nothing is added to the other side: it is the answer, as a string.
        let empty = |v: S::V| v.kind() == Kind::String && self.store.with_string(v, <[u16]>::is_empty);
        if empty(a.get()) || empty(b.get()) {
            self.charge(1)?;
            return self.to_string(if empty(a.get()) { b } else { a });
        }
        // Both are measured before either is copied. Only what is no string yet is written out first.
        let sides = [(a, self.written(a)?), (b, self.written(b)?)];
        let [x, y] = sides.each_ref().map(|(v, units)| match units {
            Some(units) => units.len(),
            None => self.store.with_string(v.get(), <[u16]>::len),
        });
        if !crate::convert::string_fits(x.checked_add(y)) {
            return Err(self.error(ErrorKind::Range, "Invalid string length"));
        }
        // The copy is work a long loop of small additions never shows otherwise.
        self.charge(1 + ((x + y) >> 6) as u32)?;
        if sides[0].1.is_none() && sides[1].1.is_none() {
            return self.store.concat_strings(a, b).map_err(OutOfMemory::halt);
        }
        let mut joined = self.joined.take();
        joined.reserve(x + y);
        for (v, units) in &sides {
            match units {
                Some(units) => joined.extend_from_slice(units),
                None => self.store.with_string(v.get(), |units| joined.extend_from_slice(units)),
            }
        }
        let sum = self.store.new_string(&joined).map_err(OutOfMemory::halt);
        if joined.capacity() <= MOST_KEPT {
            joined.clear();
            self.joined.set(joined);
        }
        sum
    }
}
