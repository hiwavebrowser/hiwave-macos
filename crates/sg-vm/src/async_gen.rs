//! Async generators (`async function*`): queued `next`/`return`/`throw` requests, `await`, and `yield`.
use crate::embed::RealmGuard;
use crate::generator::{Sent, FRAME, HOW, PC, VALUE, WAITING};
use crate::interp::{Failure, Halt, Vm, RESERVE};
use crate::registers::{intrinsic, kept};
use crate::scope::{Local, Scope};
use crate::store::{names, Attrs, Callable, Class, ErrorKind, Key, OutOfMemory, Store, Word};
use sg_bytecode::Function;
use std::cell::Cell;

// Slots 0..=4 match `generator.rs` so `Op::Suspend` / `Op::Resumed` work identically on `Class::AsyncGenerator`.
pub(crate) const AG_STATE: u8 = 0;
pub(crate) const AG_QUEUE: u8 = 5;
pub(crate) const AG_WAIT_KIND: u8 = 6;
const AG_SLOTS: u8 = 7;

// States: note `WAITING == 1` is written by `Op::Suspend` (yielded).
const AG_START: i32 = 0;
const AG_YIELD: i32 = WAITING;
pub(crate) const AG_AWAIT: i32 = 4;
const AG_RUNNING: i32 = 2;
const AG_DONE: i32 = 3;

pub(crate) const WAIT_BODY: i32 = 0;
const WAIT_RETURN_ARG: i32 = 1;
const WAIT_RETURN_DONE: i32 = 2;

const REQ_EACH: u32 = 3;

type R<T> = Result<T, Halt>;

impl<S: Store> Vm<S> {
    /// Creates a `Class::AsyncGenerator` instance for `Op::Generator` when `f.flags.async_fn` is set.
    #[inline(never)]
    pub(crate) fn async_gen_made(&self, f: &Function, base: usize, d: u8, to: u32) -> R<()> {
        let size = u16::try_from(f.frame_size()).map_err(|_| Halt::Unsupported("an async generator with a frame this large"))?;
        let registers = self.store.registers();
        let cx = Scope::open(self);
        let callee = cx.root(registers[base].get())?;
        let mut proto = cx.get(callee, names::PROTOTYPE)?;
        for realm in [kept::ASYNC_GENERATOR_PROTO, intrinsic::OBJECT_PROTO] {
            if !cx.is_object(proto) {
                proto = cx.at(realm);
            }
        }
        let gen = cx.object_with(proto, Class::AsyncGenerator, AG_SLOTS)?;
        let frame = cx.root(self.store.new_env(cx.cell(cx.undefined())?, size).map_err(OutOfMemory::halt)?)?;
        let queue = cx.array()?;
        cx.set_slot(gen, FRAME, frame);
        cx.set_slot(gen, AG_QUEUE, queue);
        cx.set_slot(gen, AG_WAIT_KIND, cx.int(WAIT_BODY));
        cx.set_slot(gen, AG_STATE, cx.int(AG_START));
        registers[base + usize::from(d)].set(cx.peek(gen));
        self.generator_kept(f, base, d, to);
        cx.set_slot(gen, AG_STATE, cx.int(AG_START));
        Ok(())
    }

    /// Enqueues a `next`/`return`/`throw` request on `gen` and returns its promise.
    pub(crate) fn async_gen_enqueue(&self, gen: &Cell<S::V>, how: Sent, value: &Cell<S::V>) -> R<S::V> {
        let cx = Scope::open(self);
        let gen_l = cx.root(gen.get())?;
        let val_l = cx.root(value.get())?;
        let promise = (self.promises.get().make)(&cx)?;
        let queue = cx.slot(gen_l, AG_QUEUE)?;
        let end = cx.array_length(queue);
        cx.define(queue, Key::Index(end), cx.int(how as i32), Attrs::DATA)?;
        cx.define(queue, Key::Index(end + 1), val_l, Attrs::DATA)?;
        cx.define(queue, Key::Index(end + 2), promise, Attrs::DATA)?;
        let state = self.store.slot(cx.peek(gen_l), AG_STATE).as_int32().unwrap_or(AG_DONE);
        if matches!(state, AG_START | AG_YIELD | AG_DONE) {
            self.async_gen_drain(cx.cell(gen_l)?)?;
        }
        Ok(cx.peek(promise))
    }

    /// Processes queued requests on `gen` until the queue empties or the generator suspends on `await`.
    fn async_gen_drain(&self, gen: &Cell<S::V>) -> R<()> {
        loop {
            let state = self.store.slot(gen.get(), AG_STATE).as_int32().unwrap_or(AG_DONE);
            if !matches!(state, AG_START | AG_YIELD | AG_DONE) {
                return Ok(());
            }
            let queue_raw = self.store.slot(gen.get(), AG_QUEUE);
            if self.store.length(queue_raw) < REQ_EACH {
                return Ok(());
            }
            let cx = Scope::open(self);
            let gen_l = cx.root(gen.get())?;
            let queue = cx.slot(gen_l, AG_QUEUE)?;
            let how = match cx.to_int32(cx.get(queue, Key::Index(0))?)? {
                1 => Sent::Return,
                2 => Sent::Throw,
                _ => Sent::Next,
            };
            let arg = cx.get(queue, Key::Index(1))?;
            if state == AG_DONE || (state == AG_START && how != Sent::Next) {
                self.async_gen_done(cx.peek(gen_l));
                if how == Sent::Return {
                    cx.set_slot(gen_l, AG_WAIT_KIND, cx.int(WAIT_RETURN_DONE));
                    cx.set_slot(gen_l, AG_STATE, cx.int(AG_AWAIT));
                    (self.promises.get().wait)(&cx, arg, gen_l)?;
                    return Ok(());
                }
                let promise = pop_front_promise(&cx, queue)?;
                if how == Sent::Throw {
                    (self.promises.get().reject)(&cx, promise, arg)?;
                } else {
                    let res = iter_result(&cx, cx.undefined(), true)?;
                    (self.promises.get().resolve)(&cx, promise, res)?;
                }
                continue;
            }
            if how == Sent::Return {
                cx.set_slot(gen_l, AG_WAIT_KIND, cx.int(WAIT_RETURN_ARG));
                cx.set_slot(gen_l, AG_STATE, cx.int(AG_AWAIT));
                (self.promises.get().wait)(&cx, arg, gen_l)?;
                return Ok(());
            }
            let settled = self.async_gen_step(cx.cell(gen_l)?, how, cx.cell(arg)?)?;
            if !settled {
                return Ok(());
            }
        }
    }

    /// Resumes an `AsyncGenerator` from the promise job queue after an `await` or `return(arg)` settled.
    pub(crate) fn resume_async_gen(&self, gen: &Cell<S::V>, value: &Cell<S::V>, throws: bool) -> R<()> {
        let wait_kind = self.store.slot(gen.get(), AG_WAIT_KIND).as_int32().unwrap_or(WAIT_BODY);
        self.store.set_slot(gen.get(), AG_WAIT_KIND, S::V::int32(WAIT_BODY));
        if wait_kind == WAIT_RETURN_DONE {
            let cx = Scope::open(self);
            let gen_l = cx.root(gen.get())?;
            let val_l = cx.root(value.get())?;
            let queue = cx.slot(gen_l, AG_QUEUE)?;
            self.async_gen_done(cx.peek(gen_l));
            let promise = pop_front_promise(&cx, queue)?;
            if throws {
                (self.promises.get().reject)(&cx, promise, val_l)?;
            } else {
                let res = iter_result(&cx, val_l, true)?;
                (self.promises.get().resolve)(&cx, promise, res)?;
            }
            return self.async_gen_drain(cx.cell(gen_l)?);
        }
        let how = if throws {
            Sent::Throw
        } else if wait_kind == WAIT_RETURN_ARG {
            Sent::Return
        } else {
            Sent::Next
        };
        if self.async_gen_step(gen, how, value)? {
            self.async_gen_drain(gen)?;
        }
        Ok(())
    }

    /// Runs one bytecode step of `gen`. Returns `Ok(true)` if the front request settled, `Ok(false)` if awaiting.
    fn async_gen_step(&self, gen: &Cell<S::V>, how: Sent, value: &Cell<S::V>) -> R<bool> {
        let store = &self.store;
        if self.too_deep() {
            return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
        }
        self.charge(1)?;
        let frame = store.slot(gen.get(), FRAME);
        let Some(Callable::Script { code, realm, .. }) = store.callable(store.env_get(frame, 0, 0)) else {
            return Err(Halt::Unsupported("an async generator without its function"));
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
        store.set_slot(gen.get(), HOW, S::V::int32(how as i32));
        store.set_slot(gen.get(), VALUE, value.get());
        store.set_slot(gen.get(), AG_STATE, S::V::int32(AG_RUNNING));
        let pc = store.slot(gen.get(), PC).as_int32().unwrap_or(0);
        self.resuming.set(Some(crate::interp::GoingOn::at(pc as u32)));
        let result = self.execute(loaded, None, base, 0, false);
        store.set_top(base);
        match result {
            Ok(_) if store.slot(gen.get(), AG_STATE).as_int32() == Some(AG_AWAIT) => Ok(false),
            Ok(v) if store.slot(gen.get(), AG_STATE).as_int32() == Some(AG_YIELD) => {
                let cx = Scope::open(self);
                let val_l = cx.root(v)?;
                let gen_l = cx.root(gen.get())?;
                let promise = pop_front_promise(&cx, cx.slot(gen_l, AG_QUEUE)?)?;
                let res = iter_result(&cx, val_l, false)?;
                (self.promises.get().resolve)(&cx, promise, res)?;
                Ok(true)
            }
            Ok(v) => {
                let cx = Scope::open(self);
                let val_l = cx.root(v)?;
                let gen_l = cx.root(gen.get())?;
                self.async_gen_done(cx.peek(gen_l));
                let promise = pop_front_promise(&cx, cx.slot(gen_l, AG_QUEUE)?)?;
                let res = iter_result(&cx, val_l, true)?;
                (self.promises.get().resolve)(&cx, promise, res)?;
                Ok(true)
            }
            Err(Halt::Throw) => {
                let cx = Scope::open(self);
                let err_l = cx.root(store.take_pending())?;
                let gen_l = cx.root(gen.get())?;
                self.async_gen_done(cx.peek(gen_l));
                let promise = pop_front_promise(&cx, cx.slot(gen_l, AG_QUEUE)?)?;
                (self.promises.get().reject)(&cx, promise, err_l)?;
                Ok(true)
            }
            Err(stop) => {
                self.async_gen_done(gen.get());
                Err(stop)
            }
        }
    }

    fn async_gen_done(&self, gen: S::V) {
        self.store.set_slot(gen, AG_STATE, S::V::int32(AG_DONE));
        self.store.set_slot(gen, FRAME, S::V::undefined());
    }

    /// Sets an async generator function's prototype and `.prototype` object.
    pub(crate) fn furnish_async_generator(&self, cx: &Scope<'_, S>, f: Local) -> R<()> {
        let (functions, gens) = (cx.at(kept::ASYNC_GENERATOR_FUNCTION_PROTO), cx.at(kept::ASYNC_GENERATOR_PROTO));
        if cx.is_object(functions) {
            cx.set_proto(f, functions)?;
        }
        let proto = if cx.is_object(gens) { cx.object_with(gens, Class::Ordinary, 0)? } else { cx.object()? };
        cx.define(f, names::PROTOTYPE, proto, Attrs::WRITABLE)
    }
}

fn iter_result<'s, S: Store>(cx: &'s Scope<'_, S>, value: Local, done: bool) -> R<Local<'s>> {
    let obj = cx.object()?;
    cx.define(obj, names::VALUE, value, Attrs::DATA)?;
    cx.define(obj, names::DONE, cx.boolean(done), Attrs::DATA)?;
    Ok(obj)
}

fn pop_front_promise<'s, S: Store>(cx: &'s Scope<'_, S>, queue: Local) -> R<Local<'s>> {
    let len = cx.array_length(queue);
    let promise = cx.get(queue, Key::Index(2))?;
    for i in REQ_EACH..len {
        let v = cx.get(queue, Key::Index(i))?;
        cx.define(queue, Key::Index(i - REQ_EACH), v, Attrs::DATA)?;
    }
    cx.store().set_length(cx.peek(queue), len.saturating_sub(REQ_EACH));
    Ok(promise)
}

impl<S: Store> Scope<'_, S> {
    /// Enqueues a `next`/`return`/`throw` request on a [`Class::AsyncGenerator`] and returns its Promise.
    pub fn async_send(&self, generator: Local, how: Sent, value: Local) -> R<Local<'_>> {
        debug_assert_eq!(self.class(generator), Class::AsyncGenerator);
        let p = self.vm().async_gen_enqueue(self.cell(generator)?, how, self.cell(value)?)?;
        self.root(p)
    }
}
