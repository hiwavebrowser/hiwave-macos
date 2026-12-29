//! Iterators as the interpreter drives them, spread, and the rest of an object.
use crate::interp::{truthy, Failure, Halt, Vm};
use sg_bytecode::{Op, NEAR};
use crate::scope::Scope;
use crate::store::{names, Attrs, ErrorKind, Key, OutOfMemory, Store, Word};
use std::cell::Cell;

type R<T> = Result<T, Halt>;

impl<S: Store> Vm<S> {
    /// The instructions of iteration, spread and patterns, apart from the others so that each function stays small.
    #[inline(never)]
    pub(crate) fn iteration_op(&self, op: &Op, r: &[Cell<S::V>; NEAR]) -> Result<(), Halt> {
        let store = &self.store;
        macro_rules! set {
            ($d:expr, $v:expr) => {{
                let v = $v;
                r[usize::from($d)].set(v)
            }};
        }
        macro_rules! ok {
            ($e:expr) => {
                match $e {
                    Ok(v) => v,
                    Err(e) => return Err(Failure::halt(e)),
                }
            };
        }
        match *op {
            Op::IteratorNext { d, i, n, done } => {
                let flag = &r[usize::from(done)];
                let mut value = S::V::undefined();
                if !truthy(store, flag.get()) {
                    // What `next` throws leaves the iterator finished.
                    flag.set(S::V::bool(true));
                    if let Some(given) = ok!(self.iterator_step(&r[usize::from(i)], &r[usize::from(n)])) {
                        value = given;
                        flag.set(S::V::bool(false));
                    }
                }
                set!(d, value);
            }
            Op::IteratorRest { d, i, n, done } => set!(d, ok!(self.iterator_rest(&r[usize::from(i)], &r[usize::from(n)], &r[usize::from(done)]))),
            Op::CopyRest { d, a, keys } => set!(d, ok!(self.copy_rest(&r[usize::from(a)], &r[usize::from(keys)]))),
            Op::Spread { o, a } => ok!(self.spread(&r[usize::from(o)], &r[usize::from(a)])),
            Op::CopyProps { o, a } => ok!(self.copy_properties(&r[usize::from(o)], &r[usize::from(a)])),
            Op::CallList { d, f, this, list } => set!(d, ok!(self.call_list(&r[usize::from(f)], &r[usize::from(this)], &r[usize::from(list)]))),
            Op::GetIterator { d, n, a } => ok!(self.get_iterator(&r[usize::from(a)], &r[usize::from(d)], &r[usize::from(n)])),
            Op::GetAsyncIterator { d, n, a, sync } => ok!(self.get_async_iterator(
                &r[usize::from(a)],
                &r[usize::from(d)],
                &r[usize::from(n)],
                &r[usize::from(sync)],
            )),
            Op::CheckIterResult { a } => {
                if !r[usize::from(a)].get().is_object() {
                    return Err(self.unworded(ErrorKind::Type, "Iterator result is not an object"));
                }
            }
            Op::IteratorClose { i, quiet } => ok!(self.iterator_close(&r[usize::from(i)], quiet != 0)),
            _ => unreachable!("an instruction the loop runs itself"),
        }
        Ok(())
    }

    /// `GetIterator(value)`: the object `value[Symbol.iterator]()` gives, and its `next` as it is now.
    #[inline(never)]
    pub(crate) fn get_iterator(&self, value: &Cell<S::V>, iterator: &Cell<S::V>, next: &Cell<S::V>) -> R<()> {
        let method = if value.get().is_nullish() { S::V::undefined() } else { self.get(value, Key::ITERATOR)? };
        if self.store.callable(method).is_none() {
            return Err(self.unworded(ErrorKind::Type, "The value is not iterable"));
        }
        let made = self.call(method, value, &[])?;
        if !made.is_object() {
            return Err(self.unworded(ErrorKind::Type, "Result of the Symbol.iterator method is not an object"));
        }
        iterator.set(made);
        next.set(S::V::undefined());
        next.set(self.get(iterator, names::NEXT)?);
        Ok(())
    }

    /// `GetIterator(value, async)`: prefers `Symbol.asyncIterator`, falling back to `Symbol.iterator` (`sync = true`).
    #[inline(never)]
    pub(crate) fn get_async_iterator(
        &self,
        value: &Cell<S::V>,
        iterator: &Cell<S::V>,
        next: &Cell<S::V>,
        sync: &Cell<S::V>,
    ) -> R<()> {
        let method = if value.get().is_nullish() { S::V::undefined() } else { self.get(value, Key::ASYNC_ITERATOR)? };
        if method.is_nullish() {
            self.get_iterator(value, iterator, next)?;
            sync.set(S::V::bool(true));
            return Ok(());
        }
        if self.store.callable(method).is_none() {
            return Err(self.unworded(ErrorKind::Type, "The value is not async iterable"));
        }
        let made = self.call(method, value, &[])?;
        if !made.is_object() {
            return Err(self.unworded(ErrorKind::Type, "Result of the Symbol.asyncIterator method is not an object"));
        }
        iterator.set(made);
        next.set(S::V::undefined());
        next.set(self.get(iterator, names::NEXT)?);
        sync.set(S::V::bool(false));
        Ok(())
    }

    /// One turn of an iterator: its next value, or `None` when it says it is done.
    #[inline(never)]
    pub(crate) fn iterator_step(&self, iterator: &Cell<S::V>, next: &Cell<S::V>) -> R<Option<S::V>> {
        let result = self.call(next.get(), iterator, &[])?;
        if !result.is_object() {
            return Err(self.unworded(ErrorKind::Type, "Iterator result is not an object"));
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
            Ok(Some(result)) if !quiet && !result.is_object() => Err(self.unworded(ErrorKind::Type, "Iterator result is not an object")),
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
                return Err(self.unworded(ErrorKind::Range, "Invalid array length"));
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
                return Err(self.unworded(ErrorKind::Range, "Invalid array length"));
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
        // The compiler makes the list; a register that holds anything else is its mistake, and stops the program.
        if !keys.get().is_object() {
            return Err(Halt::Unsupported("an object rest without its list of keys"));
        }
        // A set: every key of the source is asked for in it.
        let mut excluded = std::collections::HashSet::new();
        for i in 0..self.store.length(keys.get()) {
            let each = cx.child();
            let key = self.store.own(keys.get(), Key::Index(i)).map_or(S::V::undefined(), |p| p.value);
            excluded.insert(self.to_key(each.cell(each.root(key)?)?)?);
        }
        let object = cx.object()?;
        self.copy_properties_but(cx.cell(object)?, source, &excluded)?;
        Ok(cx.peek(object))
    }

    /// `...source` in an object literal (`CopyDataProperties`).
    #[inline(never)]
    pub(crate) fn copy_properties(&self, object: &Cell<S::V>, source: &Cell<S::V>) -> R<()> {
        self.copy_properties_but(object, source, &std::collections::HashSet::new())
    }

    fn copy_properties_but(&self, object: &Cell<S::V>, source: &Cell<S::V>, excluded: &std::collections::HashSet<Key>) -> R<()> {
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
        if length > (1 << 17) {
            return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
        }
        let mut args = Vec::new();
        for i in 0..length {
            let value = self.store.own(list.get(), Key::Index(i)).map_or(S::V::undefined(), |p| p.value);
            args.push(cx.cell(cx.root(value)?)?);
        }
        self.call(f.get(), this, &args)
    }
}
