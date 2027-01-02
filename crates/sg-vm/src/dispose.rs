//! Runtime support for `using` and `await using` declarations (`AddDisposable`, `DisposeSync`, `DisposePop`, `SuppressError`).
use crate::interp::{truthy, Halt, Vm};
use crate::registers::kept;
use crate::scope::{Local, Scope};
use crate::store::{names, Attrs, Class, ErrorKind, Key, Store, Word};
use std::cell::Cell;

const EACH: u32 = 3;

type R<T> = Result<T, Halt>;

impl<S: Store> Vm<S> {
    /// Registers `value` on disposable stack array `stack` (`async_mode`: `false` for `using`, `true` for `await using`).
    #[inline(never)]
    pub(crate) fn add_disposable(&self, stack: &Cell<S::V>, value: &Cell<S::V>, async_mode: bool) -> R<()> {
        let cx = Scope::open(self);
        let stack = cx.root(stack.get())?;
        let val = cx.root(value.get())?;
        if cx.is_nullish(val) {
            if async_mode {
                push_triple(&cx, stack, cx.undefined(), val, 1)?;
            }
            return Ok(());
        }
        if !cx.is_object(val) {
            return Err(self.unworded(ErrorKind::Type, "An object is expected with `using` declarations"));
        }
        let (method, mode) = if async_mode {
            let m = cx.get(val, Key::ASYNC_DISPOSE)?;
            if cx.is_callable(m) {
                (m, 1)
            } else if !cx.is_nullish(m) {
                return Err(self.error(ErrorKind::Type, "Symbol(Symbol.asyncDispose) is not a function"));
            } else {
                let sync_m = cx.get(val, Key::DISPOSE)?;
                if !cx.is_callable(sync_m) {
                    return Err(self.error(ErrorKind::Type, "Symbol(Symbol.dispose) is not a function"));
                }
                (sync_m, 2)
            }
        } else {
            let m = cx.get(val, Key::DISPOSE)?;
            if !cx.is_callable(m) {
                return Err(self.error(ErrorKind::Type, "Symbol(Symbol.dispose) is not a function"));
            }
            (m, 0)
        };
        push_triple(&cx, stack, method, val, mode)
    }

    /// Disposes all resources in `stack` synchronously in LIFO order, suppressing secondary throws into `SuppressedError`.
    #[inline(never)]
    pub(crate) fn dispose_sync(&self, stack: &Cell<S::V>, err: &Cell<S::V>, why: &Cell<S::V>) -> R<()> {
        let cx = Scope::open(self);
        let stack = cx.root(stack.get())?;
        let mut has_err = why.get().as_int32() == Some(1);
        let cur_err = cx.root(if has_err { err.get() } else { S::V::undefined() })?;
        let len = self.store.length(cx.peek(stack));
        let mut end = len;
        while end >= EACH {
            end -= EACH;
            let each = cx.child();
            each.charge(1)?;
            let method = each.get(stack, Key::Index(end))?;
            let value = each.get(stack, Key::Index(end + 1))?;
            self.store.set_length(cx.peek(stack), end);
            if each.is_undefined(method) {
                continue;
            }
            match each.call(method, value, &[]) {
                Ok(_) => {}
                Err(Halt::Throw) => {
                    let thrown = each.caught()?;
                    let next = if has_err {
                        make_suppressed(&each, thrown, cur_err)?
                    } else {
                        thrown
                    };
                    cx.assign(cur_err, next);
                    has_err = true;
                }
                Err(halt) => return Err(halt),
            }
        }
        if has_err {
            return Err(cx.throw(cur_err));
        }
        Ok(())
    }

    /// Pops the last `(method, value, mode)` triple from `stack`; returns `false` when empty.
    #[inline(never)]
    pub(crate) fn dispose_pop(&self, stack: &Cell<S::V>, f: &Cell<S::V>, o: &Cell<S::V>, mode: &Cell<S::V>) -> R<bool> {
        let len = self.store.length(stack.get());
        if len < EACH {
            return Ok(false);
        }
        let base = len - EACH;
        let cx = Scope::open(self);
        let s = cx.root(stack.get())?;
        let m = cx.get(s, Key::Index(base))?;
        let v = cx.get(s, Key::Index(base + 1))?;
        let md = cx.get(s, Key::Index(base + 2))?;
        self.store.set_length(cx.peek(s), base);
        f.set(cx.peek(m));
        o.set(cx.peek(v));
        mode.set(cx.peek(md));
        Ok(true)
    }

    /// Combines `new_err` with `prev` into a `SuppressedError` if `has_err` is truthy, else returns `new_err`.
    #[inline(never)]
    pub(crate) fn suppress_error(&self, prev: &Cell<S::V>, new_err: &Cell<S::V>, has_err: &Cell<S::V>) -> R<S::V> {
        if !truthy(&self.store, has_err.get()) {
            return Ok(new_err.get());
        }
        let cx = Scope::open(self);
        let p = cx.root(prev.get())?;
        let n = cx.root(new_err.get())?;
        let made = make_suppressed(&cx, n, p)?;
        Ok(cx.peek(made))
    }
}

fn push_triple<S: Store>(cx: &Scope<'_, S>, stack: Local, method: Local, value: Local, mode: i32) -> R<()> {
    let end = cx.array_length(stack);
    cx.define(stack, Key::Index(end), method, Attrs::DATA)?;
    cx.define(stack, Key::Index(end + 1), value, Attrs::DATA)?;
    cx.define(stack, Key::Index(end + 2), cx.int(mode), Attrs::DATA)
}

fn make_suppressed<'s, S: Store>(cx: &'s Scope<'_, S>, error: Local, hidden: Local) -> R<Local<'s>> {
    let proto = cx.at(kept::SUPPRESSED_ERROR_PROTO);
    let is_error = cx.is_object(proto);
    let made = if is_error {
        cx.object_with(proto, Class::Error, Class::ERROR_SLOTS)?
    } else {
        cx.object()?
    };
    let text = cx.string("An error was suppressed during disposal")?;
    cx.define(made, names::MESSAGE, text, Attrs::HIDDEN)?;
    if is_error {
        cx.set_slot(made, 2, text);
    }
    cx.define(made, cx.key("error")?, error, Attrs::HIDDEN)?;
    cx.define(made, cx.key("suppressed")?, hidden, Attrs::HIDDEN)?;
    Ok(made)
}
