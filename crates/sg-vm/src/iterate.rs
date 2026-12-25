//! Iterators as the interpreter drives them, and spread.
use crate::interp::{Failure, Halt, Vm};
use crate::scope::Scope;
use crate::store::{names, Attrs, ErrorKind, Key, OutOfMemory, Store, Word};
use std::cell::Cell;

type R<T> = Result<T, Halt>;

impl<S: Store> Vm<S> {
    /// `GetIterator(value)`: the object `value[Symbol.iterator]()` gives, and its `next` as it is now.
    #[inline(never)]
    pub(crate) fn get_iterator(&self, value: &Cell<S::V>, iterator: &Cell<S::V>, next: &Cell<S::V>) -> R<()> {
        let method = if value.get().is_nullish() { S::V::undefined() } else { self.get(value, Key::ITERATOR)? };
        if self.store.callable(method).is_none() {
            return Err(self.error(ErrorKind::Type, "The value is not iterable"));
        }
        let made = self.call(method, value, &[])?;
        if !made.is_object() {
            return Err(self.error(ErrorKind::Type, "Result of the Symbol.iterator method is not an object"));
        }
        iterator.set(made);
        next.set(S::V::undefined());
        next.set(self.get(iterator, names::NEXT)?);
        Ok(())
    }

    /// One turn of an iterator: its next value, or `None` when it says it is done.
    #[inline(never)]
    pub(crate) fn iterator_step(&self, iterator: &Cell<S::V>, next: &Cell<S::V>) -> R<Option<S::V>> {
        let result = self.call(next.get(), iterator, &[])?;
        if !result.is_object() {
            return Err(self.error(ErrorKind::Type, "Iterator result is not an object"));
        }
        let cx = Scope::open(self);
        let result = cx.cell(cx.root(result)?)?;
        let done = self.get(result, names::DONE)?;
        if crate::interp::truthy(&self.store, done) {
            return Ok(None);
        }
        self.get(result, names::VALUE).map(Some)
    }

    /// `IteratorClose`. `quiet`: something is being thrown already, and what closing does cannot change that.
    #[inline(never)]
    pub(crate) fn iterator_close(&self, iterator: &Cell<S::V>, quiet: bool) -> R<()> {
        let close = || {
            let method = self.get(iterator, names::RETURN)?;
            if method.is_nullish() {
                return Ok(None);
            }
            self.call(method, iterator, &[]).map(Some)
        };
        match close() {
            Err(Halt::Throw) if quiet => {
                self.store.take_pending();
                Ok(())
            }
            Err(halt) => Err(halt),
            Ok(Some(result)) if !quiet && !result.is_object() => Err(self.error(ErrorKind::Type, "Iterator result is not an object")),
            Ok(_) => Ok(()),
        }
    }

    /// `...iterable` in an array literal or among arguments: appends each of its values to `array`.
    #[inline(never)]
    pub(crate) fn spread(&self, array: &Cell<S::V>, iterable: &Cell<S::V>) -> R<()> {
        let cx = Scope::open(self);
        let (iterator, next) = (cx.cell(cx.root(S::V::undefined())?)?, cx.cell(cx.root(S::V::undefined())?)?);
        self.get_iterator(iterable, iterator, next)?;
        loop {
            let each = cx.child();
            each.charge(1)?;
            let Some(value) = self.iterator_step(iterator, next)? else { return Ok(()) };
            let value = each.cell(each.root(value)?)?;
            let n = self.store.length(array.get());
            if n == u32::MAX {
                return Err(self.error(ErrorKind::Range, "Invalid array length"));
            }
            self.store.define_data(array, Key::Index(n), Attrs::DATA, value).map_err(OutOfMemory::halt)?;
        }
    }

    /// `...source` in an object literal (`CopyDataProperties`).
    #[inline(never)]
    pub(crate) fn copy_properties(&self, object: &Cell<S::V>, source: &Cell<S::V>) -> R<()> {
        if source.get().is_nullish() {
            return Ok(());
        }
        let cx = Scope::open(self);
        let from = cx.cell(cx.root(self.to_object(source)?)?)?;
        for key in self.own_keys(from)? {
            let each = cx.child();
            each.charge(1)?;
            let Some(own) = self.own_property(from, key)? else { continue };
            if own.attrs.enumerable() {
                let value = each.cell(each.root(self.get(from, key)?)?)?;
                self.create_data(object, key, value)?;
            }
        }
        Ok(())
    }

    /// Calls `f` on `this` with the elements of `list`, an array the compiler made.
    #[inline(never)]
    pub(crate) fn call_list(&self, f: &Cell<S::V>, this: &Cell<S::V>, list: &Cell<S::V>) -> R<S::V> {
        let cx = Scope::open(self);
        let length = self.store.length(list.get());
        let mut args = Vec::new();
        for i in 0..length {
            let value = self.store.own(list.get(), Key::Index(i)).map_or(S::V::undefined(), |p| p.value);
            args.push(cx.cell(cx.root(value)?)?);
        }
        self.call(f.get(), this, &args)
    }
}
