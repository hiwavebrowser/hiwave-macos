//! What an instruction of the interpreter does that may run code of the page without being a call: conversions, `...`,
//! `instanceof`, iterators, proxies. The interpreter notes its instruction first, so that a walk over the calls
//! under way (`origin.rs`) comes by it. Compiled code does not come here: its frames are in [`Vm::jit_frames`].
//!
//! Only an operand that can have such code is noted. Numbers, strings and plain fields pay nothing for it.

use super::{Halt, Loaded, Relation, Vm};
use crate::numeric::Operator;
use crate::store::{Class, Store, Word};
use sg_bytecode::{Op, NEAR};
use std::cell::Cell;

/// A function and where it goes on after the instruction it is at.
type At<'a> = (&'a Loaded, usize);
type R<T> = Result<T, Halt>;

impl<S: Store> Vm<S> {
    /// Does `f`, with the function in the frames of what it runs. The loop has no closure of its own for this: one that
    /// borrows the loop's state would keep that state out of registers.
    #[inline(always)]
    pub(super) fn noted<T>(&self, (at, next): At<'_>, f: impl FnOnce() -> T) -> T {
        let _frame = self.origin.enter_interpreted(at.id, next.saturating_sub(1) as u32);
        f()
    }

    /// [`Vm::object_op`] for the instructions that may run code of the page whatever they are given.
    #[inline(never)]
    pub(super) fn object_op_noted(&self, at: At<'_>, op: &Op, r: &[Cell<S::V>; NEAR]) -> R<()> {
        self.noted(at, move || self.object_op(op, r, at.0))
    }

    #[inline(always)]
    pub(super) fn add_at(&self, at: At<'_>, a: S::V, b: S::V) -> R<S::V> {
        if a.is_object() || b.is_object() { self.add_noted(at, a, b) } else { self.add_values(a, b) }
    }

    #[inline(never)]
    fn add_noted(&self, at: At<'_>, a: S::V, b: S::V) -> R<S::V> {
        self.noted(at, move || self.add_values(a, b))
    }

    #[inline(always)]
    pub(super) fn arithmetic_at(&self, at: At<'_>, op: Operator, a: S::V, b: S::V) -> R<S::V> {
        if a.is_object() || b.is_object() { self.arithmetic_noted(at, op, a, b) } else { self.arithmetic(op, a, b) }
    }

    #[cold]
    #[inline(never)]
    fn arithmetic_noted(&self, at: At<'_>, op: Operator, a: S::V, b: S::V) -> R<S::V> {
        self.noted(at, move || self.arithmetic(op, a, b))
    }

    #[cold]
    #[inline(never)]
    pub(super) fn unary_at(&self, at: At<'_>, op: Operator, a: S::V) -> R<S::V> {
        if a.is_object() {
            return self.noted(at, move || self.unary(op, a));
        }
        self.unary(op, a)
    }

    /// `ToNumber`, `ToNumeric` and `ToString`, each as `convert` does it.
    #[inline(always)]
    pub(super) fn converted<T>(&self, at: At<'_>, a: S::V, convert: fn(&Self, S::V) -> R<T>) -> R<T> {
        if a.is_object() { self.converted_noted(at, a, convert) } else { convert(self, a) }
    }

    #[inline(never)]
    fn converted_noted<T>(&self, at: At<'_>, a: S::V, convert: fn(&Self, S::V) -> R<T>) -> R<T> {
        self.noted(at, move || convert(self, a))
    }

    #[inline(always)]
    pub(super) fn relation_at(&self, at: At<'_>, a: S::V, b: S::V, relation: Relation) -> R<bool> {
        if a.is_object() || b.is_object() { self.relation_noted(at, a, b, relation) } else { self.relation(a, b, relation) }
    }

    #[inline(never)]
    fn relation_noted(&self, at: At<'_>, a: S::V, b: S::V, relation: Relation) -> R<bool> {
        self.noted(at, move || self.relation(a, b, relation))
    }

    /// `==`, which converts an object only against a primitive that is there.
    #[inline(always)]
    pub(super) fn loose_equal_at(&self, at: At<'_>, a: S::V, b: S::V) -> R<bool> {
        let converts = a.is_object() != b.is_object() && !a.is_nullish() && !b.is_nullish();
        if converts { self.loose_equal_noted(at, a, b) } else { self.loose_equal(a, b) }
    }

    #[inline(never)]
    fn loose_equal_noted(&self, at: At<'_>, a: S::V, b: S::V) -> R<bool> {
        self.noted(at, move || self.loose_equal(a, b))
    }

    /// `===`, which converts nothing. It has the form of the other for the loop's sake.
    #[inline(always)]
    pub(super) fn strict_equal_at(&self, _: At<'_>, a: S::V, b: S::V) -> R<bool> {
        self.strict_equal(a, b)
    }

    #[inline(never)]
    pub(super) fn for_in_next_at(&self, at: At<'_>, state: &Cell<S::V>) -> R<Option<S::V>> {
        self.noted(at, move || self.for_in_next(state))
    }

    #[inline(never)]
    pub(super) fn iterator_step_at(&self, at: At<'_>, iterator: &Cell<S::V>, next: &Cell<S::V>) -> R<Option<S::V>> {
        self.noted(at, move || self.iterator_step(iterator, next))
    }

    /// A member or a field is defined. A constructor may have put a proxy in the place of the new object, or an array,
    /// whose `length` is a number, or a typed array, which converts all that is put in it.
    #[inline(never)]
    pub(super) fn member_op(&self, (at, next): At<'_>, op: &Op, r: &[Cell<S::V>; NEAR]) -> R<()> {
        if let Op::DefineMember { o, a, .. } = *op {
            if r[usize::from(a)].get().is_object() && self.converts(r[usize::from(o)].get()) {
                return self.noted((at, next), move || self.object_op(op, r, at));
            }
        }
        self.origin.aside.set(Some((at.id, (next as u32).wrapping_sub(1))));
        let done = self.object_op(op, r, at);
        self.origin.aside.set(None);
        done
    }

    fn converts(&self, target: S::V) -> bool {
        let class = target.is_object().then(|| self.store.class(target));
        class.is_some_and(|class| class == Class::Array || class.element_size().is_some())
    }

    /// `await` and what an async function ends with. An object is asked for its `then`.
    #[inline(never)]
    pub(super) fn async_op(&self, (at, next): At<'_>, op: &Op, base: usize) -> R<()> {
        let (Op::Await { a, .. } | Op::AsyncSettle { a, .. }) = *op else { return Ok(()) };
        let object = self.store.registers()[base + usize::from(a)].get().is_object();
        let _frame = object.then(|| self.origin.enter_interpreted(at.id, next.saturating_sub(1) as u32));
        match *op {
            Op::Await { d, a, g, to } => self.async_await(&at.f, base, d, a, g, to),
            Op::AsyncSettle { d, g, a, reject } => self.async_settle(&at.origin, base, d, g, a, reject),
            _ => Ok(()),
        }
    }

    /// `object.#name` and `object.#name = value`. Only an accessor is code.
    #[inline(never)]
    pub(super) fn private_op(&self, at: At<'_>, op: &Op, r: &[Cell<S::V>; NEAR]) -> R<()> {
        let (Op::GetPrivate { o, k, .. } | Op::SetPrivate { o, k, .. }) = *op else { return self.object_op(op, r, at.0) };
        let (object, key) = (r[usize::from(o)].get(), Self::private_key(r[usize::from(k)].get()));
        let found = if object.is_object() { self.store.own(object, key) } else { None };
        match (*op, found) {
            (_, Some(p)) if p.attrs.accessor() => return self.object_op_noted(at, op, r),
            (Op::GetPrivate { d, .. }, Some(p)) => r[usize::from(d)].set(p.value),
            (Op::SetPrivate { a, .. }, Some(p)) if p.attrs.writable() => {
                self.store.put(object, key, r[usize::from(a)].get());
            }
            _ => return self.object_op(op, r, at.0),
        }
        Ok(())
    }
}
