//! Async functions and `await`: suspended frame state and resumption through the promise job queue.
use crate::embed::RealmGuard;
use crate::generator::{Sent, DONE, FRAME, HOW, MODULE_WAIT, PC, RUNNING, STATE, VALUE, WAITING};
use crate::interp::{Failure, Halt, Vm, RESERVE};
use crate::registers::kept;
use crate::scope::{Local, Scope};
use crate::store::{Callable, Class, ErrorKind, OutOfMemory, Store, Word};
use sg_bytecode::Function;
use std::cell::Cell;

/// Slot 5 holds the promise returned by the async function call.
const PROMISE: u8 = 5;
const ASYNC_SLOTS: u8 = 6;

type R<T> = Result<T, Halt>;

/// Default [`crate::Resume`] callback installed on [`Vm::new`].
pub(crate) fn async_resume<S: Store>(cx: &Scope<'_, S>, suspended: Local<'_>, value: Local<'_>, throws: bool) -> R<()> {
    cx.vm().resume_async(cx.cell(suspended)?, cx.cell(value)?, throws)
}

impl<S: Store> Vm<S> {
    /// [`sg_bytecode::Op::Async`]: creates the return promise and async suspension record into register `d`.
    #[inline(never)]
    pub(crate) fn async_made(&self, base: usize, d: u8) -> R<()> {
        let cx = Scope::open(self);
        let promise = (self.promises.get().make)(&cx)?;
        let state = cx.object_with(cx.null(), Class::Ordinary, ASYNC_SLOTS)?;
        cx.set_slot(state, STATE, cx.int(RUNNING));
        cx.set_slot(state, PROMISE, promise);
        self.store.registers()[base + usize::from(d)].set(cx.peek(state));
        Ok(())
    }

    /// [`sg_bytecode::Op::Await`]: saves the frame into async state `g` to resume at `to`, awaits `a`, and puts the
    /// function's promise into `d`.
    #[inline(never)]
    pub(crate) fn async_await(&self, f: &Function, base: usize, d: u8, a: u8, g: u8, to: u32) -> R<()> {
        let size = u16::try_from(f.frame_size()).map_err(|_| Halt::Unsupported("an async function with a frame this large"))?;
        let cx = Scope::open(self);
        let (state, awaited) = {
            let regs = self.store.registers();
            (cx.root(regs[base + usize::from(g)].get())?, cx.root(regs[base + usize::from(a)].get())?)
        };
        let mut frame = cx.slot(state, FRAME)?;
        if cx.is_undefined(frame) {
            frame = cx.root(self.store.new_env(cx.cell(cx.undefined())?, size).map_err(OutOfMemory::halt)?)?;
            cx.set_slot(state, FRAME, frame);
        }
        {
            let regs = self.store.registers();
            let raw = cx.peek(frame);
            for i in 0..f.frame_size() {
                self.store.env_set(raw, 0, i as u16, regs[base + i].get());
            }
        }
        cx.set_slot(state, PC, cx.int(to as i32));
        if cx.class(state) == Class::AsyncGenerator {
            cx.set_slot(state, crate::async_gen::AG_WAIT_KIND, cx.int(crate::async_gen::WAIT_BODY));
            cx.set_slot(state, STATE, cx.int(crate::async_gen::AG_AWAIT));
            if let Err(err) = (self.promises.get().wait)(&cx, awaited, state) {
                cx.set_slot(state, STATE, cx.int(RUNNING));
                return Err(err);
            }
            self.store.registers()[base + usize::from(d)].set(S::V::undefined());
            return Ok(());
        }
        cx.set_slot(state, STATE, cx.int(WAITING));
        if let Err(err) = (self.promises.get().wait)(&cx, awaited, state) {
            cx.set_slot(state, STATE, cx.int(RUNNING));
            return Err(err);
        }
        let promise = cx.slot(state, PROMISE)?;
        self.store.registers()[base + usize::from(d)].set(cx.peek(promise));
        Ok(())
    }

    /// [`sg_bytecode::Op::AsyncSettle`]: settles the promise of async state `g` with `a`, drops its frame, and writes
    /// the promise to `d`.
    #[inline(never)]
    pub(crate) fn async_settle(&self, origin: &crate::ScriptOrigin, base: usize, d: u8, g: u8, a: u8, reject: i8) -> R<()> {
        let cx = Scope::open(self);
        let (state, value) = {
            let regs = self.store.registers();
            (cx.root(regs[base + usize::from(g)].get())?, cx.root(regs[base + usize::from(a)].get())?)
        };
        cx.set_slot(state, STATE, cx.int(DONE));
        cx.set_slot(state, FRAME, cx.undefined());
        let promise = cx.slot(state, PROMISE)?;
        if reject == 0 {
            (self.promises.get().resolve)(&cx, promise, value)?;
        } else {
            let effective = self.origin.take_throw(self).map(|s| s.origin).unwrap_or_else(|| origin.clone());
            let _origin_guard = self.origin.enter_origin(effective);
            (self.promises.get().reject)(&cx, promise, value)?;
        }
        self.store.registers()[base + usize::from(d)].set(cx.peek(promise));
        Ok(())
    }

    /// Resumes a suspended async function from the promise job queue.
    fn resume_async(&self, state: &Cell<S::V>, value: &Cell<S::V>, throws: bool) -> R<()> {
        if !state.get().is_object() {
            return Err(Halt::Unsupported("await"));
        }
        if self.store.class(state.get()) == Class::AsyncGenerator {
            return self.resume_async_gen(state, value, throws);
        }
        if self.store.slot(state.get(), STATE).as_int32() == Some(MODULE_WAIT) {
            let id = self.store.slot(state.get(), VALUE).as_int32().unwrap_or(0) as u32;
            return self.on_module_settled(id, value.get(), throws);
        }
        let store = &self.store;
        if self.too_deep() {
            return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
        }
        self.charge(1)?;
        let frame = store.slot(state.get(), FRAME);
        let Some(Callable::Script { code, realm, .. }) = store.callable(store.env_get(frame, 0, 0)) else {
            return Err(Halt::Unsupported("an async function without its function"));
        };
        let _realm_guard = RealmGuard::enter(store, u32::from(realm));
        let loaded = self.loaded(code);
        let (registers, base, size) = (store.registers(), store.top(), loaded.f.frame_size());
        if base + size + 4 * RESERVE > registers.len() {
            return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
        }
        for i in 0..size {
            registers[base + i].set(store.env_get(frame, 0, i as u16));
        }
        let how = if throws { Sent::Throw } else { Sent::Next };
        store.set_slot(state.get(), HOW, S::V::int32(how as i32));
        store.set_slot(state.get(), VALUE, value.get());
        store.set_slot(state.get(), STATE, S::V::int32(RUNNING));
        let pc = store.slot(state.get(), PC).as_int32().unwrap_or(0);
        self.resuming.set(Some(crate::interp::GoingOn::at(pc as u32)));
        let result = self.execute(loaded, None, base, 0, false);
        store.set_top(base);
        match result {
            Ok(_) => Ok(()),
            Err(stop) => {
                store.set_slot(state.get(), STATE, S::V::int32(DONE));
                store.set_slot(state.get(), FRAME, S::V::undefined());
                Err(stop)
            }
        }
    }

    /// Sets a new async function's prototype to `%AsyncFunction.prototype%` (async functions have no `.prototype`).
    pub(crate) fn furnish_async(&self, cx: &Scope<'_, S>, f: Local) -> R<()> {
        let proto = cx.at(kept::ASYNC_FUNCTION_PROTO);
        if cx.is_object(proto) {
            cx.set_proto(f, proto)?;
        }
        Ok(())
    }
}
