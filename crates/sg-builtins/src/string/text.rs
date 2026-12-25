//! A string's text as the methods see it: its length, one unit, the whole of it lent while a closure runs, and a new
//! string filled in place. No other file here knows how the store keeps a string.
use crate::Out;
use sg_vm::{names, Halt, Local, Scope, Store};

/// How many units the longest string has, as in V8 on a 64-bit machine.
pub(super) const MAX_LENGTH: usize = 536_870_888;

/// Text the store lends: a byte for each unit where every unit is below 256, or the units.
#[derive(Clone, Copy)]
pub(super) enum Lent<'a> {
    One(&'a [u8]),
    Two(&'a [u16]),
}

/// Runs the same code over either kind of text, compiled for each.
macro_rules! each {
    ($text:expr, $units:ident => $body:expr) => {
        match $text {
            Lent::One($units) => $body,
            Lent::Two($units) => $body,
        }
    };
}
pub(super) use each;

/// What a text is made of.
pub(super) trait Unit: Copy + PartialEq {
    fn unit(self) -> u16;
    /// This unit in a text of `Self`, where such a text can have it.
    fn of(unit: u16) -> Option<Self>;
}

impl Unit for u8 {
    fn unit(self) -> u16 {
        u16::from(self)
    }
    fn of(unit: u16) -> Option<u8> {
        u8::try_from(unit).ok()
    }
}

impl Unit for u16 {
    fn unit(self) -> u16 {
        self
    }
    fn of(unit: u16) -> Option<u16> {
        Some(unit)
    }
}

impl<'a> Lent<'a> {
    pub(super) fn len(self) -> usize {
        each!(self, units => units.len())
    }

    pub(super) fn at(self, i: usize) -> u16 {
        each!(self, units => units[i].unit())
    }

    pub(super) fn cut(self, from: usize, to: usize) -> Lent<'a> {
        match self {
            Lent::One(units) => Lent::One(&units[from..to]),
            Lent::Two(units) => Lent::Two(&units[from..to]),
        }
    }

    /// Whether a unit may be above 255.
    pub(super) fn wide(self) -> bool {
        matches!(self, Lent::Two(_))
    }

    pub(super) fn all(self, mut f: impl FnMut(u16) -> bool) -> bool {
        each!(self, units => units.iter().all(|u| f(u.unit())))
    }

    pub(super) fn same(self, other: Lent) -> bool {
        match (self, other) {
            (Lent::One(a), Lent::One(b)) => a == b,
            (Lent::Two(a), Lent::Two(b)) => a == b,
            (Lent::One(a), Lent::Two(b)) | (Lent::Two(b), Lent::One(a)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.unit() == *b),
        }
    }
}

/// The budget a pass over `units` units spends.
pub(super) fn work(units: usize) -> u32 {
    u32::try_from(units / 64).unwrap_or(u32::MAX - 1) + 1
}

pub(super) fn length<S: Store>(cx: &Scope<'_, S>, string: Local) -> usize {
    cx.store().with_string(cx.peek(string), <[u16]>::len)
}

/// Unit `i`, which the string has.
pub(super) fn unit<S: Store>(cx: &Scope<'_, S>, string: Local, i: usize) -> u16 {
    cx.store().with_string(cx.peek(string), |units| units[i])
}

/// Lends the string's text to `f`, which must allocate nothing in the store.
pub(super) fn lend<S: Store, R>(cx: &Scope<'_, S>, string: Local, f: impl FnOnce(Lent) -> R) -> R {
    cx.store().with_string(cx.peek(string), |units| f(Lent::Two(units)))
}

/// A new string of `len` units, `wide` if one may be above 255. `write` puts exactly that many; what it puts is not in
/// the store yet, so it may use the store between two texts that are lent. Too long is V8's `RangeError`, before any
/// memory is asked for.
pub(super) fn fill<'s, S: Store>(cx: &'s Scope<'_, S>, len: usize, _wide: bool, write: impl FnOnce(&mut Filler) -> Result<(), Halt>) -> Out<'s> {
    if len > MAX_LENGTH {
        return Err(too_long(cx));
    }
    if len == 0 {
        return cx.key_value(names::EMPTY);
    }
    // All at once: copying the longest string there is takes a fraction of a second.
    cx.charge(work(len))?;
    let mut filler = Filler { units: Vec::new() };
    filler.units.try_reserve_exact(len).map_err(|_| Halt::Unsupported("out of memory"))?;
    write(&mut filler)?;
    debug_assert_eq!(filler.units.len(), len);
    cx.string_units(&filler.units)
}

pub(super) fn too_long<S: Store>(cx: &Scope<'_, S>) -> Halt {
    cx.range_error("Invalid string length")
}

/// A string being filled, from its start.
pub(super) struct Filler {
    units: Vec<u16>,
}

impl Filler {
    pub(super) fn put(&mut self, text: Lent) {
        match text {
            Lent::One(units) => self.units.extend(units.iter().map(|u| u.unit())),
            Lent::Two(units) => self.units.extend_from_slice(units),
        }
    }

    /// `text` over and over until `count` units are there: each copy is of all that the ones before it wrote.
    pub(super) fn cycle(&mut self, text: Lent, count: usize) {
        let start = self.units.len();
        self.put(text.cut(0, text.len().min(count)));
        loop {
            let done = self.units.len() - start;
            let more = done.min(count - done);
            if more == 0 {
                return;
            }
            self.units.extend_from_within(start..start + more);
        }
    }
}
