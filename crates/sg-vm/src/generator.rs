//! Generators: the object a call of a generator function makes, and how its function stops and goes on.
//!
//! A generator that is not running keeps the registers of its function's frame in an environment of the store, a
//! heap object like any other: counted, and found by a collection. Going on copies them back to the top of the
//! register stack, wherever that is by then, and enters the loop at the instruction kept beside them; stopping
//! copies them out again. Nothing holds a place in the register stack across the two.

use crate::embed::RealmGuard;
use crate::interp::{Failure, Halt, Vm, RESERVE};
use crate::registers::{intrinsic, kept};
use crate::scope::{Local, Scope};
use crate::store::{names, Callable, Class, ErrorKind, OutOfMemory, Store, Word};
use sg_bytecode::Function;
use std::cell::Cell;

/// How a generator is told to go on: `next`, `return` or `throw`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sent {
    Next,
    Return,
    Throw,
}

/// The slots of a [`Class::Generator`] (also shared with async function state).
pub(crate) const STATE: u8 = 0;
/// The environment with the registers, `undefined` once the generator is done.
pub(crate) const FRAME: u8 = 1;
/// The instruction to go on at.
pub(crate) const PC: u8 = 2;
/// How it was told to go on, and with what: read by [`sg_bytecode::Op::Resumed`].
pub(crate) const HOW: u8 = 3;
pub(crate) const VALUE: u8 = 4;
const SLOTS: u8 = 5;

/// A generator's states. One that waits at its start has run none of its body.
const START: i32 = 0;
pub(crate) const WAITING: i32 = 1;
pub(crate) const RUNNING: i32 = 2;
pub(crate) const DONE: i32 = 3;
/// Marker in slot `STATE` of a waiter object notifying an async module's settlement.
pub(crate) const MODULE_WAIT: i32 = 4;

type R<T> = Result<T, Halt>;

impl<S: Store> Vm<S> {
    /// [`sg_bytecode::Op::Generator`]: the generator of the call whose frame is at `base`, into register `d`.
    #[inline(never)]
    pub(crate) fn generator_made(&self, f: &Function, base: usize, d: u8, to: u32) -> R<()> {
        if f.flags.async_fn {
            return self.async_gen_made(f, base, d, to);
        }
        let size = u16::try_from(f.frame_size()).map_err(|_| Halt::Unsupported("a generator with a frame this large"))?;
        let registers = self.store.registers();
        let cx = Scope::open(self);
        let callee = cx.root(registers[base].get())?;
        // The function's `prototype` as it is now, or the realm's when that is no object.
        let mut proto = cx.get(callee, names::PROTOTYPE)?;
        for realm in [kept::GENERATOR_PROTO, intrinsic::OBJECT_PROTO] {
            if !cx.is_object(proto) {
                proto = cx.at(realm);
            }
        }
        let generator = cx.object_with(proto, Class::Generator, SLOTS)?;
        // An environment with no outer one: nothing reads it by depth.
        let frame = cx.root(self.store.new_env(cx.cell(cx.undefined())?, size).map_err(OutOfMemory::halt)?)?;
        self.store.set_slot(cx.peek(generator), FRAME, cx.peek(frame));
        self.store.set_slot(cx.peek(generator), STATE, S::V::int32(START));
        registers[base + usize::from(d)].set(cx.peek(generator));
        self.generator_kept(f, base, d, to);
        self.store.set_slot(cx.peek(generator), STATE, S::V::int32(START));
        Ok(())
    }

    /// [`sg_bytecode::Op::Suspend`]: the frame at `base` goes into the generator in register `g`, to go on at `to`.
    /// Nothing is made, so this cannot fail.
    pub(crate) fn generator_kept(&self, f: &Function, base: usize, g: u8, to: u32) {
        let registers = self.store.registers();
        let generator = registers[base + usize::from(g)].get();
        let frame = self.store.slot(generator, FRAME);
        for i in 0..f.frame_size() {
            self.store.env_set(frame, 0, i as u16, registers[base + i].get());
        }
        self.store.set_slot(generator, PC, S::V::int32(to as i32));
        self.store.set_slot(generator, STATE, S::V::int32(WAITING));
    }

    /// [`sg_bytecode::Op::Resumed`]: what the generator in register `g` was told, into `d` and `m`.
    pub(crate) fn generator_told(&self, base: usize, d: u8, m: u8, g: u8) -> R<()> {
        let registers = self.store.registers();
        let generator = registers[base + usize::from(g)].get();
        let value = self.store.slot(generator, VALUE);
        self.store.set_slot(generator, VALUE, S::V::undefined());
        let how = self.store.slot(generator, HOW).as_int32();
        if how == Some(Sent::Throw as i32) {
            self.store.set_pending(value);
            return Err(Halt::Throw);
        }
        registers[base + usize::from(d)].set(value);
        registers[base + usize::from(m)].set(S::V::bool(how == Some(Sent::Return as i32)));
        Ok(())
    }

    /// Tells `generator` to go on. The answer is what it yields or returns, and whether it is done.
    pub(crate) fn resume(&self, generator: &Cell<S::V>, how: Sent, value: &Cell<S::V>) -> R<(S::V, bool)> {
        let store = &self.store;
        let state = store.slot(generator.get(), STATE).as_int32().unwrap_or(DONE);
        if state == RUNNING {
            return Err(self.error(ErrorKind::Type, "Generator is already running"));
        }
        if state == DONE || (state == START && how != Sent::Next) {
            // One that has not started ends here, without running any of its body.
            self.generator_done(generator.get());
            return match how {
                Sent::Next => Ok((S::V::undefined(), true)),
                Sent::Return => Ok((value.get(), true)),
                Sent::Throw => {
                    store.set_pending(value.get());
                    Err(Halt::Throw)
                }
            };
        }
        // Going on is a call no instruction made, and counts as one.
        if self.too_deep() {
            return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
        }
        self.charge(1)?;
        let frame = store.slot(generator.get(), FRAME);
        let Some(Callable::Script { code, realm, .. }) = store.callable(store.env_get(frame, 0, 0)) else {
            return Err(Halt::Unsupported("a generator without its function"));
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
        store.set_slot(generator.get(), HOW, S::V::int32(how as i32));
        store.set_slot(generator.get(), VALUE, value.get());
        store.set_slot(generator.get(), STATE, S::V::int32(RUNNING));
        let pc = store.slot(generator.get(), PC).as_int32().unwrap_or(0);
        self.resuming.set(Some(crate::interp::GoingOn::at(pc as u32)));
        let result = self.execute(loaded, None, base, 0, false);
        store.set_top(base);
        match result {
            Ok(v) if store.slot(generator.get(), STATE).as_int32() == Some(WAITING) => Ok((v, false)),
            Ok(v) => {
                self.generator_done(generator.get());
                Ok((v, true))
            }
            Err(Halt::Throw) => {
                self.generator_done(generator.get());
                Err(Halt::Throw)
            }
            // After a stop nothing looks at the generator again.
            Err(stop) => Err(stop),
        }
    }

    fn generator_done(&self, generator: S::V) {
        self.store.set_slot(generator, STATE, S::V::int32(DONE));
        self.store.set_slot(generator, FRAME, S::V::undefined());
    }

    /// A new generator function's own properties beside `length` and `name`: its prototype is the realm's for
    /// generator functions, and its `prototype` a new object with nothing in it.
    pub(crate) fn furnish_generator(&self, cx: &Scope<'_, S>, f: Local) -> R<()> {
        let (functions, generators) = (cx.at(kept::GENERATOR_FUNCTION_PROTO), cx.at(kept::GENERATOR_PROTO));
        if cx.is_object(functions) {
            cx.set_proto(f, functions)?;
        }
        let proto = if cx.is_object(generators) { cx.object_with(generators, Class::Ordinary, 0)? } else { cx.object()? };
        cx.define(f, names::PROTOTYPE, proto, crate::store::Attrs::WRITABLE)
    }
}

impl<'v, S: Store> Scope<'v, S> {
    /// Tells a generator to go on: `generator` must be of [`Class::Generator`]. The answer is what it yields or
    /// returns, and whether it is done.
    pub fn send(&self, generator: Local, how: Sent, value: Local) -> R<(Local<'_>, bool)> {
        debug_assert_eq!(self.class(generator), Class::Generator);
        let (v, done) = self.vm().resume(self.cell(generator)?, how, self.cell(value)?)?;
        Ok((self.root(v)?, done))
    }
}
