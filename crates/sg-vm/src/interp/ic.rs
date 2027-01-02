//! Inline-cache epoch synchronization, IC fast/slow ops, and ARM64 JIT tier-up entry for [`Vm`].

use super::{intrinsic, jit_host::Host, realm::sync_realm, Bridge, Failure, Frame, Halt, Loaded, Vm, FUEL, JIT_TIER_THRESHOLD, MAX_FRAMES, RESERVE};
use crate::store::{Attrs, PropIcSlot, Store, Word, IC_ELEM_DENSE, IC_ELEM_TYPED, IC_PROTO_GETTER, IC_PROTO_SETTER};
use sg_bytecode::NEAR;
use std::cell::Cell;

pub(super) enum JitStep<V> {
    Continue,
    Returned(V),
    Halt(Halt),
}

impl Loaded {
    #[inline]
    pub(super) fn ensure_ic(&self) -> &[Cell<PropIcSlot>] {
        self.ic.get_or_init(|| (0..self.f.feedback).map(|_| Cell::new(PropIcSlot::default())).collect())
    }

    #[inline]
    pub(super) fn ensure_call_ic(&self) -> &[Cell<sg_jit::CallIcSlot>] {
        self.call_ic.get_or_init(|| (0..self.f.feedback).map(|_| Cell::new(sg_jit::CallIcSlot::empty())).collect())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn clear_ic(&self, epoch: u64) {
        if let Some(slots) = self.ic.get() {
            for slot in slots {
                slot.set(PropIcSlot::default());
            }
        }
        self.ic_populated.set(false);
        self.ic_epoch.set(epoch);
    }
}

/// For a stop without a reason, which no helper gives.
const STOPPED: Halt = Halt::Unsupported("compiled code stopped");

impl<S: Store> Vm<S> {
    /// Enables or disables the ARM64 JIT on this VM (useful for differential interpreter-vs-JIT tests).
    pub fn set_jit_enabled(&self, on: bool) {
        self.jit_enabled.set(on && cfg!(all(target_os = "macos", target_arch = "aarch64")));
    }

    /// Returns whether the ARM64 JIT is currently enabled on this VM.
    pub fn jit_enabled(&self) -> bool {
        self.jit_enabled.get()
    }

    /// Has every function loaded from now on compiled at its first call, so that a test's short programs run as machine
    /// code too.
    pub fn compile_at_first_call(&self) {
        self.jit_head_start.set(JIT_TIER_THRESHOLD);
    }

    /// Gives machine code `bytes` of memory at most. Functions compiled before keep what they have.
    pub fn set_jit_memory_limit(&self, bytes: usize) {
        self.jit.replace(sg_jit::JitArena::with_limit(bytes));
    }

    /// The bytes of machine code made since the limit was set, and how many functions stay in the interpreter because
    /// there was no memory for theirs.
    pub fn jit_memory(&self) -> (usize, usize) {
        let jit = self.jit.borrow();
        (jit.emitted_bytes(), jit.refused())
    }

    /// Lazily compiles `at` into the VM's W^X `JitArena`, returning its compiled code if eligible. The answer is final:
    /// a function for which there was no memory stays in the interpreter, also when another VM gives memory back.
    pub(super) fn ensure_compiled<'a>(&self, at: &'a Loaded) -> Option<&'a sg_jit::CompiledFn> {
        // Machine code reads its caches by slot number without a bound: a function with places past its last
        // slot ([`sg_bytecode::SHARED_FEEDBACK`], which no table of caches has an entry for) stays in the interpreter.
        if !self.jit_enabled.get() || at.f.feedback == sg_bytecode::SHARED_FEEDBACK {
            return None;
        }
        at.compiled
            .get_or_init(|| sg_jit::compile_function(&mut self.jit.borrow_mut(), &at.f))
            .as_ref()
    }

    /// Records that `at.ic` now holds at least one populated entry so `clear_all_ics` only
    /// walks populated functions instead of every function ever loaded into the VM.
    #[inline(always)]
    pub(super) fn note_ic_populated(&self, at: &Loaded) {
        if !at.ic_populated.replace(true) {
            self.populated_ics.borrow_mut().push(at.id);
        }
    }

    /// Invalidates property/element inline caches on every populated function whenever a
    /// major GC has swept shapes (`Store::shape_epoch` advanced).
    #[inline(always)]
    pub(super) fn sync_all_ics(&self) {
        let epoch = self.store.shape_epoch();
        if self.ic_epoch.get() != epoch {
            self.clear_all_ics(epoch);
        }
    }

    #[cold]
    #[inline(never)]
    fn clear_all_ics(&self, epoch: u64) {
        let mut populated = self.populated_ics.borrow_mut();
        for id in populated.drain(..) {
            self.functions.get(id).clear_ic(epoch);
        }
        self.keyed_ways.clear();
        self.ic_epoch.set(epoch);
    }

    /// The running function, for the getter, setter or proxy trap an access of its may call: nothing else says who
    /// made such a call. Only the slow paths take one, and it holds no text.
    pub(super) fn accessor_frame(&self, at: &Loaded, op: &sg_bytecode::Op) -> super::origin::OriginGuard<'_> {
        let into = std::ptr::from_ref(op).addr().wrapping_sub(at.f.code.as_ptr().addr());
        self.origin.enter_interpreted(at.id, (into / size_of::<sg_bytecode::Op>()) as u32)
    }

    #[inline(always)]
    pub(super) fn op_get_prop(
        &self,
        op: &sg_bytecode::Op,
        r: &[Cell<S::V>; NEAR],
        at: &Loaded,
        o: u8,
        name: u16,
        fb: u16,
    ) -> Result<S::V, Halt> {
        self.sync_all_ics();
        if let Some(slots) = at.ic.get() {
            let bucket = slots.get(usize::from(fb)).map_or_else(PropIcSlot::default, Cell::get);
            let obj = r[usize::from(o)].get();
            // A primitive string's entries are read from this realm's `String.prototype`, asked for each time.
            if obj.kind() == crate::store::Kind::String {
                let string_proto = self.store.registers()[intrinsic::STRING_PROTO].get();
                for entry in bucket.entries {
                    if entry.kind == 0 {
                        break;
                    }
                    if let Some(v) = self.store.ic_get_string(obj, string_proto, entry) {
                        return Ok(v);
                    }
                }
            }
            for entry in bucket.entries {
                if entry.kind == 0 {
                    break;
                }
                if let Some(v) = self.store.ic_get(obj, entry) {
                    if entry.kind == IC_PROTO_GETTER {
                        return if v.is_undefined() {
                            Ok(v)
                        } else {
                            let _frame = self.accessor_frame(at, op);
                            self.call(v, &r[usize::from(o)], &[])
                        };
                    }
                    return Ok(v);
                }
            }
        }
        let _frame = self.accessor_frame(at, op);
        self.get_prop_slow(r, at, o, name, fb)
    }

    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn op_set_prop(
        &self,
        op: &sg_bytecode::Op,
        r: &[Cell<S::V>; NEAR],
        at: &Loaded,
        o: u8,
        name: u16,
        a: u8,
        fb: u16,
        strict: bool,
    ) -> Result<(), Halt> {
        self.sync_all_ics();
        if let Some(slots) = at.ic.get() {
            let bucket = slots.get(usize::from(fb)).map_or_else(PropIcSlot::default, Cell::get);
            let (obj, val) = (r[usize::from(o)].get(), r[usize::from(a)].get());
            for entry in bucket.entries {
                if entry.kind == 0 {
                    break;
                }
                if entry.kind == IC_PROTO_SETTER {
                    if let Some(setter) = self.store.ic_get(obj, entry) {
                        if setter.is_undefined() {
                            if !strict {
                                return Ok(());
                            }
                            break;
                        }
                        let _frame = self.accessor_frame(at, op);
                        self.call(setter, &r[usize::from(o)], &[&r[usize::from(a)]])?;
                        return Ok(());
                    }
                    continue;
                }
                if self.store.ic_set(obj, entry, val) {
                    return Ok(());
                }
            }
        }
        let _frame = self.accessor_frame(at, op);
        self.set_prop_slow(r, at, o, name, a, fb, strict)
    }

    #[inline(always)]
    pub(super) fn op_define_prop(
        &self,
        r: &[Cell<S::V>; NEAR],
        at: &Loaded,
        o: u8,
        name: u16,
        a: u8,
        fb: u16,
    ) -> Result<(), Halt> {
        self.sync_all_ics();
        if let Some(slots) = at.ic.get() {
            let bucket = slots.get(usize::from(fb)).map_or_else(PropIcSlot::default, Cell::get);
            let (obj, val) = (r[usize::from(o)].get(), r[usize::from(a)].get());
            for entry in bucket.entries {
                if entry.kind == 0 {
                    break;
                }
                if self.store.ic_define(obj, entry, val) {
                    return Ok(());
                }
            }
        }
        self.define_prop_slow(r, at, o, name, a, fb)
    }

    /// Notes for machine code at `fb` how `object` has its elements. An interpreted loop over a typed array comes here at
    /// each round, mostly with a shape that is noted already.
    #[inline]
    fn note_elements(&self, at: &Loaded, fb: u16, object: S::V) {
        let shape = self.store.object_shape(object);
        if shape == 0 {
            return;
        }
        let Some(cell) = at.ensure_ic().get(usize::from(fb)) else { return };
        let mut bucket = cell.get();
        if bucket.entries.iter().any(|e| e.shape == shape && matches!(e.kind, IC_ELEM_DENSE | IC_ELEM_TYPED)) {
            return;
        }
        if let Some(plan) = self.store.ic_plan_elem(object) {
            bucket.insert(plan);
            cell.set(bucket);
            self.note_ic_populated(at);
        }
    }

    #[inline(always)]
    pub(super) fn op_get_elem(&self, op: &sg_bytecode::Op, r: &[Cell<S::V>; NEAR], at: &Loaded, o: u8, k: u8, fb: u16) -> Result<S::V, Halt> {
        self.sync_all_ics();
        let key_val = r[usize::from(k)].get();
        if let Some(i) = key_val.as_int32().filter(|&i| i >= 0) {
            if let Some(v) = self.store.ic_get_elem(r[usize::from(o)].get(), i as u32) {
                return Ok(v);
            }
            let v = self.get_elem_noted(op, r, at, o, k)?;
            self.sync_all_ics();
            self.note_elements(at, fb, r[usize::from(o)].get());
            return Ok(v);
        }
        if key_val.kind() == crate::store::Kind::String {
            if let Some(slots) = at.ic.get() {
                let bucket = slots.get(usize::from(fb)).map_or_else(PropIcSlot::default, Cell::get);
                let obj = r[usize::from(o)].get();
                for entry in bucket.entries {
                    if entry.kind == 0 {
                        break;
                    }
                    if let Some(v) = self.store.ic_get_keyed(obj, key_val, entry) {
                        return Ok(v);
                    }
                }
            }
            let awake = self.keyed_ways.awake();
            if awake {
                if let Some(v) = self.keyed_way_get(r[usize::from(o)].get(), &r[usize::from(k)]) {
                    return Ok(v);
                }
            }
            let v = self.get_elem_noted(op, r, at, o, k)?;
            self.sync_all_ics();
            if awake {
                self.keyed_way_note_get(r[usize::from(o)].get(), &r[usize::from(k)]);
            }
            if let Some(plan) = self.store.ic_plan_keyed_get(r[usize::from(o)].get(), r[usize::from(k)].get()) {
                if let Some(cell) = at.ensure_ic().get(usize::from(fb)) {
                    let mut bucket = cell.get();
                    bucket.insert(plan);
                    cell.set(bucket);
                    self.note_ic_populated(at);
                }
            }
            return Ok(v);
        }
        self.get_elem_noted(op, r, at, o, k)
    }

    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn op_set_elem(
        &self,
        op: &sg_bytecode::Op,
        r: &[Cell<S::V>; NEAR],
        at: &Loaded,
        o: u8,
        k: u8,
        a: u8,
        fb: u16,
        strict: bool,
    ) -> Result<(), Halt> {
        self.sync_all_ics();
        let key_val = r[usize::from(k)].get();
        if let Some(i) = key_val.as_int32().filter(|&i| i >= 0) {
            if self.store.ic_set_elem(r[usize::from(o)].get(), i as u32, r[usize::from(a)].get()) {
                return Ok(());
            }
            self.set_elem_noted(op, r, at, o, k, a, strict)?;
            self.sync_all_ics();
            self.note_elements(at, fb, r[usize::from(o)].get());
            return Ok(());
        }
        if key_val.kind() == crate::store::Kind::String {
            if let Some(slots) = at.ic.get() {
                let bucket = slots.get(usize::from(fb)).map_or_else(PropIcSlot::default, Cell::get);
                let (obj, val) = (r[usize::from(o)].get(), r[usize::from(a)].get());
                for entry in bucket.entries {
                    if entry.kind == 0 {
                        break;
                    }
                    if self.store.ic_set_keyed(obj, key_val, entry, val) {
                        return Ok(());
                    }
                }
            }
            let awake = self.keyed_ways.awake();
            if awake && self.keyed_way_set(r[usize::from(o)].get(), &r[usize::from(k)], r[usize::from(a)].get()) {
                return Ok(());
            }
            let before = if awake { self.keyed_way_before_set(r[usize::from(o)].get(), &r[usize::from(k)]) } else { None };
            let epoch_before = self.store.shape_epoch();
            self.set_elem_noted(op, r, at, o, k, a, strict)?;
            self.sync_all_ics();
            match before.filter(|_| self.store.shape_epoch() == epoch_before) {
                Some(before) => self.keyed_way_note_set(r[usize::from(o)].get(), before),
                None if awake => self.keyed_ways.spent_one(),
                None => {}
            }
            if let Some(plan) = self.store.ic_plan_keyed_set(r[usize::from(o)].get(), r[usize::from(k)].get()) {
                if let Some(cell) = at.ensure_ic().get(usize::from(fb)) {
                    let mut bucket = cell.get();
                    bucket.insert(plan);
                    cell.set(bucket);
                    self.note_ic_populated(at);
                }
            }
            return Ok(());
        }
        self.set_elem_noted(op, r, at, o, k, a, strict)
    }

    #[inline(never)]
    pub(super) fn get_prop_slow(&self, r: &[Cell<S::V>; NEAR], at: &Loaded, o: u8, name: u16, fb: u16) -> Result<S::V, Halt> {
        let key = at.consts[usize::from(name)].key;
        let obj = &r[usize::from(o)];
        let v = self.get(obj, key)?;
        self.sync_all_ics();
        let receiver = obj.get();
        let planned = if receiver.kind() == crate::store::Kind::String {
            self.store.ic_plan_string_get(self.store.registers()[intrinsic::STRING_PROTO].get(), key)
        } else {
            self.store.ic_plan_get(receiver, key)
        };
        if let Some(plan) = planned {
            if let Some(cell) = at.ensure_ic().get(usize::from(fb)) {
                let mut bucket = cell.get();
                bucket.insert(plan);
                cell.set(bucket);
                self.note_ic_populated(at);
            }
        }
        Ok(v)
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn set_prop_slow(
        &self,
        r: &[Cell<S::V>; NEAR],
        at: &Loaded,
        o: u8,
        name: u16,
        a: u8,
        fb: u16,
        strict: bool,
    ) -> Result<(), Halt> {
        let key = at.consts[usize::from(name)].key;
        let obj = &r[usize::from(o)];
        let epoch_before = self.store.shape_epoch();
        let from_shape = self.store.object_shape(obj.get());
        self.assign(obj, key, &r[usize::from(a)], strict)?;
        self.sync_all_ics();
        if from_shape != 0 && self.store.shape_epoch() == epoch_before {
            if let Some(plan) = self.store.ic_plan_set(obj.get(), from_shape, key) {
                if let Some(cell) = at.ensure_ic().get(usize::from(fb)) {
                    let mut bucket = cell.get();
                    bucket.insert(plan);
                    cell.set(bucket);
                    self.note_ic_populated(at);
                }
            }
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn define_prop_slow(
        &self,
        r: &[Cell<S::V>; NEAR],
        at: &Loaded,
        o: u8,
        name: u16,
        a: u8,
        fb: u16,
    ) -> Result<(), Halt> {
        let key = at.consts[usize::from(name)].key;
        let obj = &r[usize::from(o)];
        let epoch_before = self.store.shape_epoch();
        let from_shape = self.store.object_shape(obj.get());
        self.store
            .define_data(obj, key, Attrs::DATA, &r[usize::from(a)])
            .map_err(Failure::halt)?;
        self.sync_all_ics();
        if from_shape != 0 && self.store.shape_epoch() == epoch_before {
            if let Some(plan) = self.store.ic_plan_define(obj.get(), from_shape, key) {
                if let Some(cell) = at.ensure_ic().get(usize::from(fb)) {
                    let mut bucket = cell.get();
                    bucket.insert(plan);
                    cell.set(bucket);
                    self.note_ic_populated(at);
                }
            }
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn get_elem_slow(&self, r: &[Cell<S::V>; NEAR], o: u8, k: u8) -> Result<S::V, Halt> {
        let (object, key) = (&r[usize::from(o)], &r[usize::from(k)]);
        match self.own_element(object.get(), key.get()) {
            Some(v) => Ok(v),
            None => self.get_element(object, key),
        }
    }

    #[inline(never)]
    pub(super) fn set_elem_slow(&self, r: &[Cell<S::V>; NEAR], o: u8, k: u8, a: u8, strict: bool) -> Result<(), Halt> {
        let (object, key, value) = (&r[usize::from(o)], &r[usize::from(k)], &r[usize::from(a)]);
        if !self.save_primitive(object.get(), key.get(), value.get()) {
            self.write_element(object, key, value, strict)?;
        }
        Ok(())
    }

    /// [`Vm::get_elem_slow`] for the interpreter, which notes itself where the element is not simply there.
    #[inline(never)]
    fn get_elem_noted(&self, op: &sg_bytecode::Op, r: &[Cell<S::V>; NEAR], at: &Loaded, o: u8, k: u8) -> Result<S::V, Halt> {
        let (object, key) = (&r[usize::from(o)], &r[usize::from(k)]);
        if let Some(v) = self.own_element(object.get(), key.get()) {
            return Ok(v);
        }
        // Nor does a unit of a string run code; what is past its end may be found in the prototype.
        if let (crate::store::Kind::String, Some(i)) = (object.get().kind(), key.get().as_int32()) {
            if let Some(unit) = self.store.with_string(object.get(), |s| s.get(usize::try_from(i).ok()?).copied()) {
                return self.single_unit_string(unit);
            }
        }
        let _frame = self.accessor_frame(at, op);
        self.get_element(object, key)
    }

    /// [`Vm::set_elem_slow`] for the interpreter, as [`Vm::get_elem_noted`].
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn set_elem_noted(&self, op: &sg_bytecode::Op, r: &[Cell<S::V>; NEAR], at: &Loaded, o: u8, k: u8, a: u8, strict: bool) -> Result<(), Halt> {
        let (object, key, value) = (&r[usize::from(o)], &r[usize::from(k)], &r[usize::from(a)]);
        if !self.save_primitive(object.get(), key.get(), value.get()) {
            let _frame = self.accessor_frame(at, op);
            self.write_element(object, key, value, strict)?;
        }
        Ok(())
    }

    /// Attempts to tier up and execute `at` in ARM64 machine code starting at `pc`.
    /// Returns `Some(exit)` if JIT code ran, or `None` if the interpreter should execute the op.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn try_enter_jit(
        &self,
        at: &Loaded,
        val_regs: &[Cell<sg_value::Value>],
        pc: usize,
        base: usize,
        top: usize,
        constructing: bool,
        fuel: &mut u32,
        refuels: &mut u64,
        calls: &mut u64,
        bounded: bool,
        remaining: &mut u64,
        under: usize,
    ) -> Option<(sg_jit::JitExit, Option<Halt>)> {
        let hot = at.hotness.get().saturating_add(1);
        at.hotness.set(hot);
        if hot < JIT_TIER_THRESHOLD {
            return None;
        }
        let compiled = self.ensure_compiled(at)?;
        if !compiled.has_pc_entry(pc) {
            return None;
        }
        self.sync_all_ics();
        let mut jit_rem = if bounded { *remaining } else { u64::MAX };
        let host = Host { vm: self, under: self.origin.under(), stopped: Cell::new(None) };
        let exit = sg_jit::execute(
            compiled,
            &host,
            val_regs,
            at.ensure_ic(),
            at.ensure_call_ic(),
            at.id,
            pc as u32,
            base as u32,
            top as u32,
            constructing,
            fuel,
            refuels,
            calls,
            self.loop_limit,
            &mut jit_rem,
            self.store.nursery_range(),
            under as u32,
            self.stack_limit(),
            self.store.script_function_tag(self.store.active_realm()),
        );
        if bounded {
            *remaining = jit_rem;
        }
        self.store.set_top(top);
        self.sync_all_ics();
        Some((exit, host.stopped.take()))
    }

    /// Direct JIT execution fast path from `dispatch_window` for hot `fast_callable` script functions,
    /// bypassing `execute_from` / `interpret` / `Vec<Frame>` setup.
    #[inline]
    pub(super) fn call_script_window(
        &self,
        at: &Loaded,
        this: Option<S::V>,
        base: usize,
        argc: usize,
        construct: bool,
        bridge: Bridge,
    ) -> Result<S::V, Halt> {
        if !construct
            && !self.counting.get()
            && self.jit_enabled.get()
            && self.resuming.get().is_none()
        {
            if let Some(val_regs) = self.store.value_registers() {
                let hot = at.hotness.get().saturating_add(1);
                at.hotness.set(hot);
                if hot >= JIT_TIER_THRESHOLD {
                    if let Some(compiled) = self.ensure_compiled(at) {
                        if compiled.fast_callable && this.is_some() == at.f.flags.arrow {
                            let registers = self.store.registers();
                            let this_ok = !compiled.needs_this_obj || registers[base + 1].get().is_object();
                            let end = base + usize::from(compiled.frame_size);
                            let room = end.max(base + NEAR) + RESERVE <= registers.len() && bridge.frames() <= MAX_FRAMES;
                            if this_ok && room {
                                return self.run_compiled_window(at, compiled, val_regs, this, base, argc, end, bridge);
                            }
                        }
                    }
                }
            }
        }
        self.execute_from(at, this, base, argc, construct, bridge)
    }

    #[allow(clippy::too_many_arguments)]
    fn run_compiled_window(
        &self,
        at: &Loaded,
        compiled: &sg_jit::CompiledFn,
        val_regs: &[Cell<sg_value::Value>],
        this: Option<S::V>,
        base: usize,
        argc: usize,
        end: usize,
        bridge: Bridge,
    ) -> Result<S::V, Halt> {
        // A run of compiled code begun while a stop is being unwound draws on the stop's allowance as any run does.
        if !self.draw_on_stop() {
            return Err(Halt::Interrupted);
        }
        self.jit_windows.set(self.jit_windows.get() + 1);
        let registers = self.store.registers();
        if let Some(t) = this {
            registers[base + 1].set(t);
        }
        let given = argc.min(usize::from(compiled.params));
        for cell in &registers[base + given + 2..end] {
            cell.set(S::V::undefined());
        }
        let prev_top = self.store.top();
        let top = prev_top.max(end);
        self.store.set_top(top);
        self.sync_all_ics();
        let _call_guard = self.origin.enter_calls(base as u32, at.id, argc as u32, false, bridge == Bridge::Method);
        let mut fuel = FUEL;
        let mut refuels = 0u64;
        let mut calls = 0u64;
        let mut remaining = self.loop_limit;
        let host = Host { vm: self, under: self.origin.under(), stopped: Cell::new(None) };
        let exit = sg_jit::execute(
            compiled,
            &host,
            val_regs,
            at.ensure_ic(),
            at.ensure_call_ic(),
            at.id,
            0,
            base as u32,
            top as u32,
            false,
            &mut fuel,
            &mut refuels,
            &mut calls,
            self.loop_limit,
            &mut remaining,
            self.store.nursery_range(),
            bridge.frames() as u32,
            self.stack_limit(),
            self.store.script_function_tag(self.store.active_realm()),
        );
        self.units.set(self.units.get() + refuels * u64::from(FUEL) + u64::from(FUEL - fuel));
        self.calls.set(self.calls.get() + calls);
        self.sync_all_ics();
        match exit {
            sg_jit::JitExit::Return(bits) => {
                self.store.set_top(prev_top);
                Ok(S::V::from_value_bits(bits).expect("Value bits"))
            }
            sg_jit::JitExit::Throw { .. } => {
                self.store.set_top(prev_top);
                Err(Halt::Throw)
            }
            sg_jit::JitExit::Interrupted { pc } => {
                if let Some(h) = at.f.finally_handler(pc as usize) {
                    registers[base + usize::from(h.value)].set(S::V::hole());
                    let stop_grace = Some(super::STOP_GRACE);
                    self.resuming.set(Some(super::GoingOn { pc: h.target, remaining: Some(remaining), stop_grace }));
                    let res = self.execute_from(at, this, base, argc, false, bridge);
                    self.store.set_top(prev_top);
                    return res;
                }
                self.store.set_top(prev_top);
                Err(Halt::Interrupted)
            }
            sg_jit::JitExit::Bailout { pc } => {
                self.resuming.set(Some(super::GoingOn { pc, remaining: Some(remaining), stop_grace: None }));
                let res = self.execute_from(at, this, base, argc, false, bridge);
                self.store.set_top(prev_top);
                res
            }
            sg_jit::JitExit::Stopped => {
                self.store.set_top(prev_top);
                Err(host.stopped.take().unwrap_or(STOPPED))
            }
        }
    }

    /// Runs one JIT invocation if `at` is hot and compiled, updating interpreter frame state on exit.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn step_jit<'a>(
        &self,
        at: &mut &'a Loaded,
        val_regs: &[Cell<sg_value::Value>],
        pc: &mut usize,
        base: &mut usize,
        top: &mut usize,
        constructing: &mut bool,
        cur_argc: &mut u32,
        fuel: &mut u32,
        refuels: &mut u64,
        calls: &mut u64,
        bounded: bool,
        remaining: &mut u64,
        frames: &mut Vec<Frame<'a>>,
        bridge: Bridge,
    ) -> Option<JitStep<S::V>> {
        let (exit, stopped) = self.try_enter_jit(
            at, val_regs, *pc, *base, *top, *constructing, fuel, refuels, calls, bounded, remaining, bridge.frames() + frames.len(),
        )?;
        Some(match exit {
            sg_jit::JitExit::Return(bits) => {
                let v = S::V::from_value_bits(bits).expect("Value bits");
                let Some(caller) = frames.pop() else {
                    return Some(JitStep::Returned(v));
                };
                self.origin.pop_call();
                if bounded {
                    *remaining = caller.remaining;
                }
                (*pc, *base, *top, *constructing, *cur_argc, *at) = (
                    caller.pc as usize,
                    caller.base as usize,
                    caller.top as usize,
                    caller.construct,
                    caller.argc,
                    caller.at,
                );
                self.store.set_top(*top);
                sync_realm(&self.store, caller.realm);
                self.store.registers()[*base + usize::from(caller.d)].set(v);
                JitStep::Continue
            }
            sg_jit::JitExit::Throw { pc: p } => {
                *pc = (p + 1) as usize;
                JitStep::Halt(Halt::Throw)
            }
            sg_jit::JitExit::Interrupted { pc: p } => {
                *pc = (p + 1) as usize;
                JitStep::Halt(Halt::Interrupted)
            }
            sg_jit::JitExit::Bailout { pc: p } => {
                *pc = p as usize;
                JitStep::Continue
            }
            sg_jit::JitExit::Stopped => JitStep::Halt(stopped.unwrap_or(STOPPED)),
        })
    }

    /// Executes an inline-cached property, element, or global fast-path op.
    #[inline(always)]
    pub(super) fn ic_op(&self, op: &sg_bytecode::Op, r: &[Cell<S::V>; NEAR], at: &Loaded) -> Result<(), Halt> {
        match *op {
            sg_bytecode::Op::LoadGlobal { d, name, .. } | sg_bytecode::Op::LoadGlobalOrUndefined { d, name, .. } => {
                let v = self.store.global_get(at.consts[usize::from(name)].global);
                if v.kind() == crate::store::Kind::Hole {
                    let _frame = self.accessor_frame(at, op);
                    self.object_op(op, r, at)?;
                } else {
                    r[usize::from(d)].set(v);
                }
            }
            sg_bytecode::Op::StoreGlobal { name, a, .. } | sg_bytecode::Op::StoreGlobalStrict { name, a, .. } => {
                if !self.store.global_put(at.consts[usize::from(name)].global, r[usize::from(a)].get()) {
                    let _frame = self.accessor_frame(at, op);
                    self.object_op(op, r, at)?;
                }
            }
            sg_bytecode::Op::GetProp { d, o, name, fb } => r[usize::from(d)].set(self.op_get_prop(op, r, at, o, name, fb)?),
            sg_bytecode::Op::SetProp { o, name, a, fb } => self.op_set_prop(op, r, at, o, name, a, fb, at.f.flags.strict)?,
            sg_bytecode::Op::SetPropStrict { o, name, a, fb } => self.op_set_prop(op, r, at, o, name, a, fb, true)?,
            sg_bytecode::Op::DefineProp { o, name, a, fb } => self.op_define_prop(r, at, o, name, a, fb)?,
            sg_bytecode::Op::GetElem { d, o, k, fb } => r[usize::from(d)].set(self.op_get_elem(op, r, at, o, k, fb)?),
            sg_bytecode::Op::SetElem { o, k, a, fb } => self.op_set_elem(op, r, at, o, k, a, fb, at.f.flags.strict)?,
            sg_bytecode::Op::SetElemStrict { o, k, a, fb } => self.op_set_elem(op, r, at, o, k, a, fb, true)?,
            _ => unreachable!(),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Model;

    #[test]
    fn lazy_ics_stay_unallocated_until_populated_and_drain_on_clear() {
        let vm = Vm::new(Model::new(1024, 0)).expect("vm");
        let f = sg_bytecode::compile("var a = 1; a + 2;", 1 << 16).expect("compile");
        let id = vm.load(&f).expect("load");
        let loaded = vm.loaded(id);

        assert!(loaded.ic.get().is_none());
        assert!(loaded.call_ic.get().is_none());
        assert!(!loaded.ic_populated.get());
        assert!(vm.populated_ics.borrow().is_empty());

        let _ = loaded.ensure_ic();
        vm.note_ic_populated(loaded);
        vm.note_ic_populated(loaded);
        assert_eq!(vm.populated_ics.borrow().as_slice(), &[id]);
        assert!(loaded.ic_populated.get());

        vm.clear_all_ics(42);
        assert!(vm.populated_ics.borrow().is_empty());
        assert!(!loaded.ic_populated.get());
        assert_eq!(vm.ic_epoch.get(), 42);
    }
}
