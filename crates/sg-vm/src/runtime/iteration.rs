//! Enumeration and iteration: `for-in`, iterators, spread and the rest of a pattern.

use super::*;

impl<S: Store> Vm<S> {
    // ---- for-in ----

    /// The next key of a `for-in` loop, or `None` at the end. This is the language's own iterator: an object's keys
    /// are listed when the loop reaches it; a key is given if the object still has it then, nothing nearer had
    /// one of that name (enumerable or not), and it is enumerable; then the same for the prototype.
    #[inline(never)]
    pub(crate) fn for_in_next(&self, state: &Cell<S::V>) -> R<Option<S::V>> {
        if !state.get().is_object() {
            return Ok(None);
        }
        loop {
            let cx = Scope::open(self);
            let object = self.store.slot(state.get(), 0);
            if !object.is_object() {
                return Ok(None);
            }
            let object = cx.root(object)?;
            if !self.store.slot(state.get(), 1).is_object() {
                let list = cx.array()?;
                let mut n = 0;
                for key in self.own_keys(cx.cell(object)?)? {
                    if matches!(key, Key::Symbol(_)) {
                        continue;
                    }
                    let each = cx.child();
                    each.charge(1)?;
                    each.define(list, Key::Index(n), each.key_value(key)?, Attrs::DATA)?;
                    n += 1;
                }
                self.store.set_slot(state.get(), 1, cx.peek(list));
                self.store.set_slot(state.get(), 2, S::V::int32(0));
                if !self.store.slot(state.get(), 3).is_object() {
                    let met = cx.object_with(cx.null(), Class::Ordinary, 0)?;
                    self.store.set_slot(state.get(), 3, cx.peek(met));
                }
            }
            let met = cx.root(self.store.slot(state.get(), 3))?;
            loop {
                let list = self.store.slot(state.get(), 1);
                let done = self.store.slot(state.get(), 2).as_int32().unwrap_or(0) as u32;
                if done >= self.store.length(list) {
                    break;
                }
                self.store.set_slot(state.get(), 2, S::V::int32(done as i32 + 1));
                let each = cx.child();
                each.charge(1)?;
                let Some(name) = self.store.own(list, Key::Index(done)).map(|p| p.value) else { continue };
                let name = each.root(name)?;
                let key = each.to_key(name)?;
                if self.store.own(cx.peek(met), key).is_some() {
                    continue;
                }
                let Some(own) = self.own_property(cx.cell(object)?, key)? else { continue };
                each.define(met, key, each.boolean(true), Attrs::DATA)?;
                if own.attrs.enumerable() {
                    return Ok(Some(each.peek(name)));
                }
            }
            let proto = self.store.proto(cx.peek(object));
            self.store.set_slot(state.get(), 0, proto);
            self.store.set_slot(state.get(), 1, S::V::undefined());
        }
    }

    // ---- iterators ----

    /// `GetIterator(value)`: the object `value[Symbol.iterator]()` gives, and its `next` as it is now.
    #[inline(never)]
    pub(crate) fn get_iterator(&self, value: &Cell<S::V>, iterator: &Cell<S::V>, next: &Cell<S::V>) -> R<()> {
        let method = if value.get().is_nullish() { S::V::undefined() } else { self.get(value, symbols::ITERATOR)? };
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

    /// The rest element of an array pattern: what is left of the iterator, as an array. `done` is the pattern's
    /// record of whether the iterator has finished ([`sg_bytecode::Op::IteratorNext`]).
    #[inline(never)]
    pub(crate) fn iterator_rest(&self, iterator: &Cell<S::V>, next: &Cell<S::V>, done: &Cell<S::V>) -> R<S::V> {
        let cx = Scope::open(self);
        let array = cx.array()?;
        let cell = cx.cell(array)?;
        while !crate::interp::truthy(&self.store, done.get()) {
            let each = cx.child();
            each.charge(1)?;
            done.set(S::V::bool(true));
            let Some(value) = self.iterator_step(iterator, next)? else { break };
            done.set(S::V::bool(false));
            let value = each.cell(each.root(value)?)?;
            let n = self.store.length(cell.get());
            if n == u32::MAX {
                return Err(self.error(ErrorKind::Range, "Invalid array length"));
            }
            self.store.define_data(cell, Key::Index(n), Attrs::DATA, value).map_err(OutOfMemory::halt)?;
        }
        Ok(cx.peek(array))
    }

    /// The rest property of an object pattern: a new object with what `source` has, but for the keys in the array
    /// `keys`, which the compiler made.
    #[inline(never)]
    pub(crate) fn copy_rest(&self, source: &Cell<S::V>, keys: &Cell<S::V>) -> R<S::V> {
        let cx = Scope::open(self);
        let mut excluded = Vec::new();
        for i in 0..self.store.length(keys.get()) {
            let each = cx.child();
            let key = self.store.own(keys.get(), Key::Index(i)).map_or(S::V::undefined(), |p| p.value);
            excluded.push(self.to_key(each.cell(each.root(key)?)?)?);
        }
        let object = cx.object()?;
        self.copy_properties_but(cx.cell(object)?, source, &excluded)?;
        Ok(cx.peek(object))
    }

    /// `...source` in an object literal (`CopyDataProperties`).
    #[inline(never)]
    pub(crate) fn copy_properties(&self, object: &Cell<S::V>, source: &Cell<S::V>) -> R<()> {
        self.copy_properties_but(object, source, &[])
    }

    pub(super) fn copy_properties_but(&self, object: &Cell<S::V>, source: &Cell<S::V>, excluded: &[Key]) -> R<()> {
        if source.get().is_nullish() {
            return Ok(());
        }
        let cx = Scope::open(self);
        let from = cx.cell(cx.root(self.to_object(source)?)?)?;
        for key in self.own_keys(from)? {
            if excluded.contains(&key) {
                continue;
            }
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
