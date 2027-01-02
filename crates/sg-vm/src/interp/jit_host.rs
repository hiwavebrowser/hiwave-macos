//! Safe `sg_jit::JitHost` implementation for [`Vm`] (zero `unsafe` in `sg-vm`).

use super::origin::Under;
use super::{as_number, intrinsic, power, seen, truthy, window, Bridge, Failure, Halt, Loaded, Relation, Seen, Vm};
use crate::convert::to_int32;
use crate::numeric::Operator;
use crate::store::{Class, ErrorKind, Kind, Store, Word};
use sg_bytecode::{Op, NEAR};
use sg_jit::{CallIc, JitFrame, JitHost, EXIT_INTERRUPTED, EXIT_STOPPED, EXIT_THROW};
use std::cell::Cell;

impl<S: Store> Vm<S> {
    #[inline]
    fn from_bits(bits: u64) -> S::V {
        S::V::from_value_bits(bits).expect("JIT runs only on sg_value::Value stores")
    }

    /// Only near ordinary calls emit a direct-call probe. Reuse dispatch's resolution.
    pub(super) fn try_populate_call_ic(&self, at: &Loaded, fb: u16, code: u32, realm: u16, lexical: bool) {
        if u32::from(realm) != self.store.active_realm() {
            return;
        }
        let target = self.loaded(code);
        let Some(compiled) = self.ensure_compiled(target) else { return };
        if !compiled.fast_callable || compiled.has_finally || lexical != target.f.flags.arrow {
            return;
        }
        let expected_tag = self.store.script_function_tag(u32::from(realm));
        if expected_tag == 0 {
            return;
        }
        let Some(slot) = at.ensure_call_ic().get(usize::from(fb)) else { return };
        let mut bucket = slot.get();
        bucket.insert(CallIc::new(code, compiled, target.ensure_ic(), target.ensure_call_ic(), lexical));
        slot.set(bucket);
    }

    fn jit_exec_arith_op(&self, op: &Op, r: &[Cell<S::V>; NEAR], feedback: &[Cell<u8>]) -> Option<Result<(), Halt>> {
        macro_rules! get { ($a:expr) => { r[usize::from($a)].get() }; }
        macro_rules! set { ($d:expr, $v:expr) => {{ let v = $v; r[usize::from($d)].set(v) }}; }
        macro_rules! see { ($fb:expr, $bits:expr) => {{ let s = &feedback[usize::from($fb)]; s.set(s.get() | $bits) }}; }
        macro_rules! arith {
            ($op:ident, $d:expr, $a:expr, $b:expr, $fb:expr, $int:expr, $double:expr) => {{
                let (a, b): (S::V, S::V) = ($a, $b);
                let int = match (a.as_int32(), b.as_int32()) { (Some(x), Some(y)) => $int(x, y), _ => None };
                if let Some(i) = int {
                    set!($d, S::V::int32(i));
                } else {
                    see!($fb, seen(a, b));
                    if let (Some(x), Some(y)) = (a.as_f64(), b.as_f64()) {
                        set!($d, S::V::from_f64($double(x, y)));
                    } else if let (Some(x), Some(y)) = (as_number(a), as_number(b)) {
                        set!($d, S::V::number($double(x, y)));
                    } else {
                        match self.arithmetic(Operator::$op, a, b) {
                            Ok(v) => set!($d, v),
                            Err(e) => return Some(Err(e)),
                        }
                    }
                }
            }};
        }
        macro_rules! bits {
            ($op:ident, $d:expr, $a:expr, $b:expr, $fb:expr, $f:expr) => {{
                let (a, b) = (get!($a), get!($b));
                let v = if let (Some(x), Some(y)) = (a.as_int32(), b.as_int32()) {
                    $f(x, y)
                } else {
                    see!($fb, seen(a, b));
                    match (as_number(a), as_number(b)) {
                        (Some(x), Some(y)) => $f(to_int32(x), to_int32(y)),
                        _ => match self.arithmetic(Operator::$op, a, b) {
                            Ok(v) => v,
                            Err(e) => return Some(Err(e)),
                        },
                    }
                };
                set!($d, v);
            }};
        }

        match *op {
            Op::Add { d, a, b, fb } => {
                let (x, y) = (get!(a), get!(b));
                if x.kind() == Kind::String || y.kind() == Kind::String || x.is_object() || y.is_object() {
                    see!(fb, if x.is_object() || y.is_object() { Seen::OTHER } else { Seen::STRING });
                    match self.add_values(x, y) { Ok(v) => set!(d, v), Err(e) => return Some(Err(e)) }
                } else {
                    arith!(Add, d, x, y, fb, i32::checked_add, |x: f64, y: f64| x + y);
                }
            }
            Op::AddInt { d, a, i, fb } => {
                let x = get!(a);
                if x.kind() == Kind::String || x.is_object() {
                    see!(fb, if x.is_object() { Seen::OTHER } else { Seen::STRING });
                    match self.add_values(x, S::V::int32(i.into())) { Ok(v) => set!(d, v), Err(e) => return Some(Err(e)) }
                } else {
                    arith!(Add, d, x, S::V::int32(i.into()), fb, i32::checked_add, |x: f64, y: f64| x + y);
                }
            }
            Op::Sub { d, a, b, fb } => arith!(Sub, d, get!(a), get!(b), fb, i32::checked_sub, |x: f64, y: f64| x - y),
            Op::SubInt { d, a, i, fb } => arith!(Sub, d, get!(a), S::V::int32(i.into()), fb, i32::checked_sub, |x: f64, y: f64| x - y),
            Op::Inc { d, a, fb } => arith!(Inc, d, get!(a), S::V::int32(1), fb, i32::checked_add, |x: f64, y: f64| x + y),
            Op::Dec { d, a, fb } => arith!(Dec, d, get!(a), S::V::int32(1), fb, i32::checked_sub, |x: f64, y: f64| x - y),
            Op::Mul { d, a, b, fb } => arith!(Mul, d, get!(a), get!(b), fb, |x: i32, y: i32| x.checked_mul(y).filter(|p| *p != 0), |x: f64, y: f64| x * y),
            Op::Div { d, a, b, fb } => {
                let exact = |x: i32, y: i32| (y != 0 && x != 0).then(|| x.checked_div(y)).flatten().filter(|q| q.wrapping_mul(y) == x);
                arith!(Div, d, get!(a), get!(b), fb, exact, |x: f64, y: f64| x / y);
            }
            Op::Mod { d, a, b, fb } => arith!(Mod, d, get!(a), get!(b), fb, |x: i32, y: i32| (x >= 0 && y > 0).then(|| x % y), |x: f64, y: f64| x % y),
            Op::Exp { d, a, b, fb } => arith!(Exp, d, get!(a), get!(b), fb, |_: i32, _: i32| None, power),
            Op::BitAnd { d, a, b, fb } => bits!(BitAnd, d, a, b, fb, |x: i32, y: i32| S::V::int32(x & y)),
            Op::BitOr { d, a, b, fb } => bits!(BitOr, d, a, b, fb, |x: i32, y: i32| S::V::int32(x | y)),
            Op::BitXor { d, a, b, fb } => bits!(BitXor, d, a, b, fb, |x: i32, y: i32| S::V::int32(x ^ y)),
            Op::Shl { d, a, b, fb } => bits!(Shl, d, a, b, fb, |x: i32, y: i32| S::V::int32(x.wrapping_shl(y as u32))),
            Op::Shr { d, a, b, fb } => bits!(Shr, d, a, b, fb, |x: i32, y: i32| S::V::int32(x.wrapping_shr(y as u32))),
            Op::Ushr { d, a, b, fb } => bits!(Ushr, d, a, b, fb, |x: i32, y: i32| S::V::number((x as u32).wrapping_shr(y as u32).into())),
            _ => return None,
        }
        Some(Ok(()))
    }

    fn jit_exec_misc_op(&self, op: &Op, r: &[Cell<S::V>; NEAR], at: &Loaded) -> Result<(), Halt> {
        macro_rules! get { ($a:expr) => { r[usize::from($a)].get() }; }
        macro_rules! set { ($d:expr, $v:expr) => {{ let v = $v; r[usize::from($d)].set(v) }}; }
        macro_rules! see { ($fb:expr, $bits:expr) => {{ let s = &at.feedback[usize::from($fb)]; s.set(s.get() | $bits) }}; }
        match *op {
            Op::BitNot { d, a, fb } => {
                let a = get!(a);
                let v = if let Some(x) = a.as_int32() { S::V::int32(!x) } else {
                    see!(fb, seen(a, a));
                    if let Some(x) = a.as_f64() { S::V::int32(!to_int32(x)) } else { self.unary(Operator::BitNot, a)? }
                };
                set!(d, v);
            }
            Op::Neg { d, a, fb } => {
                let a = get!(a);
                if let Some(i) = a.as_int32().filter(|i| *i != 0).and_then(i32::checked_neg) {
                    set!(d, S::V::int32(i));
                } else {
                    see!(fb, seen(a, a));
                    let v = match as_number(a) { Some(x) => S::V::from_f64(-x), None => self.unary(Operator::Neg, a)? };
                    set!(d, v);
                }
            }
            Op::ToNumber { d, a } => {
                let a = get!(a);
                set!(d, if a.as_int32().is_some() || a.as_f64().is_some() { a } else { S::V::number(self.number_of(a)?) });
            }
            Op::ToNumeric { d, a } => {
                let a = get!(a);
                set!(d, if a.as_int32().is_some() || a.as_f64().is_some() { a } else { self.numeric(a)? });
            }
            Op::ToStr { d, a } => {
                let a = get!(a);
                set!(d, if a.kind() == Kind::String { a } else { self.string_of(a)? });
            }
            Op::Eq { d, a, b, .. } => set!(d, S::V::bool(self.loose_equal(get!(a), get!(b))?)),
            Op::Ne { d, a, b, .. } => set!(d, S::V::bool(!self.loose_equal(get!(a), get!(b))?)),
            Op::StrictEq { d, a, b, .. } => set!(d, S::V::bool(self.strict_equal(get!(a), get!(b))?)),
            Op::StrictNe { d, a, b, .. } => set!(d, S::V::bool(!self.strict_equal(get!(a), get!(b))?)),
            Op::Lt { d, a, b, .. } => set!(d, S::V::bool(self.relation(get!(a), get!(b), Relation::Less)?)),
            Op::Le { d, a, b, .. } => set!(d, S::V::bool(self.relation(get!(a), get!(b), Relation::LessEqual)?)),
            Op::Gt { d, a, b, .. } => set!(d, S::V::bool(self.relation(get!(a), get!(b), Relation::Greater)?)),
            Op::Ge { d, a, b, .. } => set!(d, S::V::bool(self.relation(get!(a), get!(b), Relation::GreaterEqual)?)),
            Op::NewEnv { d, outer, n } => set!(d, self.store.new_env(&r[usize::from(outer)], n).map_err(Failure::halt)?),
            Op::CopyEnv { d, a } => set!(d, self.store.copy_env(&r[usize::from(a)]).map_err(Failure::halt)?),
            Op::LoadImport { d, env, depth, slot, name } => {
                let v = self.store.env_get(get!(env), depth, slot);
                set!(d, if v.kind() == Kind::Hole { self.read_import(&r[usize::from(env)], depth, slot, at, name)? } else { v });
            }
            Op::Throw { a } => {
                let thrown = get!(a);
                self.origin.clear_throw();
                self.store.set_pending(thrown);
                return Err(Halt::Throw);
            }
            Op::ThrowConst { .. } => return Err(self.error(ErrorKind::Type, "Assignment to constant variable.")),
            Op::DeleteSuper {} => return Err(self.error(ErrorKind::Reference, "Unsupported reference to 'super'")),
            Op::CheckHole { a, name } => {
                if get!(a).kind() == Kind::Hole {
                    return Err(self.not_initialised(at, name));
                }
            }
            _ => self.object_op(op, r, at)?,
        }
        Ok(())
    }
}

/// What one run of machine code works for: the VM, and what is under the run.
pub(super) struct Host<'a, S: Store> {
    pub(super) vm: &'a Vm<S>,
    pub(super) under: Under,
    /// Why the run was stopped, after [`sg_jit::JitExit::Stopped`].
    pub(super) stopped: Cell<Option<Halt>>,
}

impl<S: Store> std::ops::Deref for Host<'_, S> {
    type Target = Vm<S>;

    fn deref(&self) -> &Vm<S> {
        self.vm
    }
}

impl<S: Store> Host<'_, S> {
    /// How machine code is left for `halt`.
    fn exit(&self, halt: Halt) -> u32 {
        match halt {
            Halt::Throw => EXIT_THROW,
            Halt::Interrupted => EXIT_INTERRUPTED,
            Halt::Unsupported(_) => {
                self.stopped.set(Some(halt));
                EXIT_STOPPED
            }
        }
    }

    /// Does with `f` what `frame` is at, which may run any program and throw. The answer is `f`'s or the way to leave.
    #[inline]
    fn at(&self, frame: JitFrame<'_>, f: impl FnOnce() -> Result<u32, Halt>) -> u32 {
        self.store.set_top(frame.top as usize);
        self.jit_frames.with(frame, self.under, || f().unwrap_or_else(|halt| self.leave(frame, halt)))
    }

    #[cold]
    fn leave(&self, frame: JitFrame<'_>, halt: Halt) -> u32 {
        if halt == Halt::Throw {
            self.note_throw(None);
        }
        self.exit(halt)
    }

    /// As [`Host::at`], for a helper whose answers 2, 3 and 4 are the ways to leave.
    fn answer(&self, frame: JitFrame<'_>, f: impl FnOnce() -> Result<u32, Halt>) -> u32 {
        let mut left = None;
        let answer = self.at(frame, || f().inspect_err(|halt| left = Some(*halt)));
        match left {
            None => answer,
            Some(Halt::Throw) => 2,
            Some(Halt::Interrupted) => 3,
            Some(Halt::Unsupported(_)) => 4,
        }
    }

    /// Takes a call window of `n` registers above `frame`.
    fn room(&self, frame: JitFrame<'_>, n: usize) -> Result<usize, Halt> {
        let window = frame.top as usize;
        if window + n + super::RESERVE > self.store.registers().len() {
            return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
        }
        self.store.set_top(window + n);
        Ok(window)
    }
}

impl<S: Store> JitHost for Host<'_, S> {
    fn jit_refuel(&self) -> u32 {
        if self.stopped() { EXIT_INTERRUPTED } else { 0 }
    }

    fn jit_exec_op(&self, frame: JitFrame<'_>) -> u32 {
        self.at(frame, || {
            let at = self.loaded(frame.loaded_id);
            let r = window(self.store.registers(), frame.base as usize);
            let op = &at.f.code[frame.pc as usize];
            self.jit_exec_arith_op(op, r, &at.feedback).unwrap_or_else(|| self.jit_exec_misc_op(op, r, at))?;
            Ok(0)
        })
    }

    fn jit_get_prop_slow(&self, frame: JitFrame<'_>, d: u8, o: u8, name: u16, fb: u16) -> u32 {
        self.at(frame, || {
            let r = window(self.store.registers(), frame.base as usize);
            r[usize::from(d)].set(self.get_prop_slow(r, self.loaded(frame.loaded_id), o, name, fb)?);
            Ok(0)
        })
    }

    fn jit_set_prop_slow(
        &self,
        frame: JitFrame<'_>,
        o: u8,
        name: u16,
        a: u8,
        fb: u16,
        strict: bool,
    ) -> u32 {
        self.at(frame, || {
            let r = window(self.store.registers(), frame.base as usize);
            self.set_prop_slow(r, self.loaded(frame.loaded_id), o, name, a, fb, strict)?;
            Ok(0)
        })
    }

    fn jit_get_elem_slow(&self, frame: JitFrame<'_>, d: u8, o: u8, k: u8, fb: u16) -> u32 {
        self.at(frame, || {
            let at = self.loaded(frame.loaded_id);
            let r = window(self.store.registers(), frame.base as usize);
            let v = self.get_elem_slow(r, o, k)?;
            // Plan before writing `r[d]`: it is often the same register as `r[o]` (`m[i][j]`) or `r[k]`. Planning
            // allocates nothing on the heap, so `v` may wait outside the registers.
            self.sync_all_ics();
            let (obj, key) = (r[usize::from(o)].get(), r[usize::from(k)].get());
            let plan = if key.as_int32().is_some_and(|i| i >= 0) {
                self.store.ic_plan_elem(obj)
            } else if key.kind() == Kind::String {
                self.store.ic_plan_keyed_get(obj, key)
            } else {
                None
            };
            if let Some(plan) = plan {
                if let Some(cell) = at.ensure_ic().get(usize::from(fb)) {
                    let mut bucket = cell.get();
                    bucket.insert(plan);
                    cell.set(bucket);
                    self.note_ic_populated(at);
                }
            }
            r[usize::from(d)].set(v);
            Ok(0)
        })
    }

    fn jit_set_elem_slow(
        &self,
        frame: JitFrame<'_>,
        o: u8,
        k: u8,
        a: u8,
        fb: u16,
        strict: bool,
    ) -> u32 {
        self.at(frame, || {
            let at = self.loaded(frame.loaded_id);
            let r = window(self.store.registers(), frame.base as usize);
            let (obj, key, val) = (r[usize::from(o)].get(), r[usize::from(k)].get(), r[usize::from(a)].get());
            if let Some(i) = key.as_int32().filter(|&i| i >= 0) {
                // No `sync_all_ics` first: the append reads only what the store itself keeps up to date.
                if self.store.ic_append_elem(obj, i as u32, val) {
                    if let Some(plan) = self.store.ic_plan_elem(obj) {
                        if let Some(cell) = at.ensure_ic().get(usize::from(fb)) {
                            let mut bucket = cell.get();
                            bucket.insert(plan);
                            cell.set(bucket);
                            self.note_ic_populated(at);
                        }
                    }
                    return Ok(0);
                }
            }
            self.set_elem_slow(r, o, k, a, strict)?;
            self.sync_all_ics();
            let (obj, key) = (r[usize::from(o)].get(), r[usize::from(k)].get());
            let plan = if key.as_int32().is_some_and(|i| i >= 0) {
                self.store.ic_plan_elem(obj)
            } else if key.kind() == Kind::String {
                self.store.ic_plan_keyed_set(obj, key)
            } else {
                None
            };
            if let Some(plan) = plan {
                if let Some(cell) = at.ensure_ic().get(usize::from(fb)) {
                    let mut bucket = cell.get();
                    bucket.insert(plan);
                    cell.set(bucket);
                    self.note_ic_populated(at);
                }
            }
            Ok(0)
        })
    }

    fn jit_load_global(&self, frame: JitFrame<'_>, d: u8, name: u16, _or_undef: bool) -> u32 {
        let at = self.loaded(frame.loaded_id);
        let r = window(self.store.registers(), frame.base as usize);
        let v = self.store.global_get(at.consts[usize::from(name)].global);
        if v.kind() != Kind::Hole {
            r[usize::from(d)].set(v);
            return 0;
        }
        self.at(frame, || self.global_op(&at.f.code[frame.pc as usize], r, at).map(|()| 0))
    }

    fn jit_store_global(&self, frame: JitFrame<'_>, name: u16, a: u8, _strict: bool) -> u32 {
        let at = self.loaded(frame.loaded_id);
        let r = window(self.store.registers(), frame.base as usize);
        if self.store.global_put(at.consts[usize::from(name)].global, r[usize::from(a)].get()) {
            return 0;
        }
        self.at(frame, || self.global_op(&at.f.code[frame.pc as usize], r, at).map(|()| 0))
    }

    fn jit_load_env(&self, base: u32, d: u8, env: u8, depth: u8, slot: u16) {
        let r = window(self.store.registers(), base as usize);
        r[usize::from(d)].set(self.store.env_get(r[usize::from(env)].get(), depth, slot));
    }

    fn jit_store_env(&self, base: u32, env: u8, depth: u8, slot: u16, a: u8) {
        let r = window(self.store.registers(), base as usize);
        self.store.env_set(r[usize::from(env)].get(), depth, slot, r[usize::from(a)].get());
    }

    fn jit_get_typed_elem(&self, base: u32, d: u8, o: u8, k: u8) -> bool {
        let r = window(self.store.registers(), base as usize);
        match self.own_element(r[usize::from(o)].get(), r[usize::from(k)].get()) {
            Some(v) => r[usize::from(d)].set(v),
            None => return false,
        }
        true
    }

    fn jit_set_typed_elem(&self, base: u32, o: u8, k: u8, a: u8) -> bool {
        let r = window(self.store.registers(), base as usize);
        self.save_primitive(r[usize::from(o)].get(), r[usize::from(k)].get(), r[usize::from(a)].get())
    }

    fn jit_call_op(&self, frame: JitFrame<'_>, d: u8, w: u8, argc: u8, fb: u16, kind: u8) -> u32 {
        self.jit_helper_calls.set(self.jit_helper_calls.get() + 1);
        self.at(frame, || {
            let at = self.loaded(frame.loaded_id);
            let registers = self.store.registers();
            let from = frame.base as usize + usize::from(w);
            let (argc, construct, bridge) = (usize::from(argc), kind != 0, Bridge::Compiled(frame.depth + 1));
            if kind == 1 {
                registers[from + 1].set(registers[from].get());
            }
            let v = if at.f.far == 0 {
                self.dispatch_window(from, argc, construct, bridge, (!construct).then_some((at, fb)))?
            } else {
                let dst = self.room(frame, 2 + argc)?;
                for i in 0..2 + argc {
                    registers[dst + i].set(registers[from + i].get());
                }
                self.call_window_from(dst, argc, construct, bridge)?
            };
            self.store.set_top(frame.top as usize);
            registers[frame.base as usize + usize::from(d)].set(v);
            Ok(0)
        })
    }

    fn jit_call_getter(&self, frame: JitFrame<'_>, d: u8, o: u8, getter_bits: u64) -> u32 {
        self.at(frame, || {
            let registers = self.store.registers();
            let dst = self.room(frame, 2)?;
            registers[dst].set(Vm::<S>::from_bits(getter_bits));
            registers[dst + 1].set(registers[frame.base as usize + usize::from(o)].get());
            let v = self.call_window(dst, 0, false)?;
            self.store.set_top(frame.top as usize);
            registers[frame.base as usize + usize::from(d)].set(v);
            Ok(0)
        })
    }

    fn jit_call_setter(&self, frame: JitFrame<'_>, o: u8, a: u8, setter_bits: u64) -> u32 {
        self.at(frame, || {
            let registers = self.store.registers();
            let dst = self.room(frame, 3)?;
            registers[dst].set(Vm::<S>::from_bits(setter_bits));
            registers[dst + 1].set(registers[frame.base as usize + usize::from(o)].get());
            registers[dst + 2].set(registers[frame.base as usize + usize::from(a)].get());
            self.call_window(dst, 1, false)?;
            self.store.set_top(frame.top as usize);
            Ok(0)
        })
    }

    fn jit_define_prop_slow(&self, frame: JitFrame<'_>, o: u8, name: u16, a: u8, fb: u16) -> u32 {
        self.at(frame, || {
            let r = window(self.store.registers(), frame.base as usize);
            self.define_prop_slow(r, self.loaded(frame.loaded_id), o, name, a, fb)?;
            Ok(0)
        })
    }

    fn jit_new_object(&self, base: u32, top: u32, d: u8) -> u32 {
        self.store.set_top(top as usize);
        let registers = self.store.registers();
        match self.store.new_object(&registers[intrinsic::OBJECT_PROTO], Class::Ordinary, 0) {
            Ok(obj) => {
                registers[base as usize + usize::from(d)].set(obj);
                0
            }
            Err(e) => self.exit(Failure::halt(e)),
        }
    }

    fn jit_new_array(&self, base: u32, top: u32, d: u8) -> u32 {
        self.store.set_top(top as usize);
        let registers = self.store.registers();
        match self.store.new_object(&registers[intrinsic::ARRAY_PROTO], Class::Array, 0) {
            Ok(arr) => {
                registers[base as usize + usize::from(d)].set(arr);
                0
            }
            Err(e) => self.exit(Failure::halt(e)),
        }
    }

    fn jit_catch_throw(&self, loaded_id: u32, exit_pc: u32, base: u32, top: u32) -> u64 {
        let at = self.loaded(loaded_id);
        let Some(h) = at.f.handler(exit_pc as usize) else {
            return 0;
        };
        let Some(compiled) = at.compiled.get().and_then(|c| c.as_ref()) else {
            return 0;
        };
        let Some(offset) = compiled.pc_offset(h.target as usize) else {
            return 0;
        };
        self.store.set_top(top as usize);
        let thrown = self.store.take_pending();
        let r = window(self.store.registers(), base as usize);
        r[usize::from(h.value)].set(thrown);
        self.sync_all_ics();
        u64::from(offset) + 1
    }

    fn jit_load_const_atom(&self, loaded_id: u32, k: u16) -> u64 {
        let at = self.loaded(loaded_id);
        self.store.atom(at.consts[usize::from(k)].atom).bits()
    }

    fn jit_write_barrier(&self, obj_bits: u64, slot: u32, val_bits: u64) {
        self.store.jit_write_barrier(Vm::<S>::from_bits(obj_bits), slot, Vm::<S>::from_bits(val_bits));
    }

    fn jit_truthy(&self, val_bits: u64) -> bool {
        truthy(&self.store, Vm::<S>::from_bits(val_bits))
    }

    fn jit_cmp_slow(&self, frame: JitFrame<'_>) -> u32 {
        self.answer(frame, || {
            let at = self.loaded(frame.loaded_id);
            let r = window(self.store.registers(), frame.base as usize);
            let res = match at.f.code[frame.pc as usize] {
                Op::JumpEq { a, b, .. } => self.loose_equal(r[usize::from(a)].get(), r[usize::from(b)].get()),
                Op::JumpNe { a, b, .. } => self.loose_equal(r[usize::from(a)].get(), r[usize::from(b)].get()).map(|v| !v),
                Op::JumpStrictEq { a, b, .. } => self.strict_equal(r[usize::from(a)].get(), r[usize::from(b)].get()),
                Op::JumpStrictNe { a, b, .. } => self.strict_equal(r[usize::from(a)].get(), r[usize::from(b)].get()).map(|v| !v),
                Op::JumpLt { a, b, .. } => self.relation(r[usize::from(a)].get(), r[usize::from(b)].get(), Relation::Less),
                Op::JumpNotLt { a, b, .. } => self.relation(r[usize::from(a)].get(), r[usize::from(b)].get(), Relation::Less).map(|v| !v),
                Op::JumpLe { a, b, .. } => self.relation(r[usize::from(a)].get(), r[usize::from(b)].get(), Relation::LessEqual),
                Op::JumpNotLe { a, b, .. } => self.relation(r[usize::from(a)].get(), r[usize::from(b)].get(), Relation::LessEqual).map(|v| !v),
                Op::JumpGt { a, b, .. } => self.relation(r[usize::from(a)].get(), r[usize::from(b)].get(), Relation::Greater),
                Op::JumpNotGt { a, b, .. } => self.relation(r[usize::from(a)].get(), r[usize::from(b)].get(), Relation::Greater).map(|v| !v),
                Op::JumpGe { a, b, .. } => self.relation(r[usize::from(a)].get(), r[usize::from(b)].get(), Relation::GreaterEqual),
                Op::JumpNotGe { a, b, .. } => self.relation(r[usize::from(a)].get(), r[usize::from(b)].get(), Relation::GreaterEqual).map(|v| !v),
                _ => return Err(Halt::Unsupported("a comparison in compiled code")),
            };
            res.map(u32::from)
        })
    }

    fn jit_for_in_next(&self, frame: JitFrame<'_>, d: u8, a: u8) -> u32 {
        self.answer(frame, || {
            let r = window(self.store.registers(), frame.base as usize);
            let Some(key) = self.for_in_next(&r[usize::from(a)])? else { return Ok(1) };
            r[usize::from(d)].set(key);
            Ok(0)
        })
    }

    fn jit_iterator_step(&self, frame: JitFrame<'_>, d: u8, i: u8, n: u8) -> u32 {
        self.answer(frame, || {
            let r = window(self.store.registers(), frame.base as usize);
            let Some(value) = self.iterator_step(&r[usize::from(i)], &r[usize::from(n)])? else { return Ok(1) };
            r[usize::from(d)].set(value);
            Ok(0)
        })
    }

    fn jit_nursery_range(&self) -> (u64, u64) {
        self.sync_all_ics();
        self.store.nursery_range()
    }
}
