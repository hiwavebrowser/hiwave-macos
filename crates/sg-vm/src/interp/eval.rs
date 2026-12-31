//! Runtime support for direct `eval(...)` and sloppy-eval dynamic `var` environments (ECMA-262 §13.3.6.1 / §19.2.1.3).
use super::*;
use crate::registers::kept;
use sg_bytecode::{compile_direct_eval, CompileError};

impl<S: Store> Vm<S> {
    /// Runs `compile` with the native stack it may use: what is left here of the budget that [`Vm::set_native_stack`]
    /// sets for a whole run, or all of it when nothing runs. With nothing left the text is not looked at.
    ///
    /// A parse uses at most the number it gets, and the passes over an unfinished tree at most as much again on top of
    /// it. With `used` of a budget `b` that is `used + 2 * (b - used)`, so `2 * b - used`: within a stack of `2 * b`, the
    /// least a thread has for its budget (`native_stack_budget_for` in rustkit-js).
    pub fn compile_text<T>(&self, compile: impl FnOnce(usize) -> Result<T, CompileError>) -> Result<T, CompileError> {
        let used = match self.stack.get() {
            0 => 0,
            origin => origin.abs_diff(stack_address()),
        };
        match self.native_stack.saturating_sub(used) {
            0 => Err(CompileError::TooDeep),
            left => compile(left),
        }
    }

    #[cold]
    pub(super) fn eval_op(&self, op: &Op, r: &[Cell<S::V>; NEAR], at: &Loaded) -> Result<(), Halt> {
        match *op {
            Op::EvalVarEnv { d, outer } => self.eval_var_env(r, d, outer),
            Op::HasOwnProp { d, o, name } => {
                self.has_own_prop(r, d, o, name, at);
                Ok(())
            }
            Op::DeclareEvalVar { o, name } => self.declare_eval_var(r, o, name, at),
            _ => unreachable!("not an eval op"),
        }
    }

    #[cold]
    pub(super) fn prepare_direct_eval(&self, op: &Op, base: usize, top: usize, at: &Loaded) -> Result<Option<(u32, usize)>, Halt> {
        match *op {
            Op::DirectEval { d, w, argc, env, site } => self.direct_eval(op, base, top, at, d, w, argc, env, site),
            Op::DirectEvalList { d, f, list, env, site } => self.direct_eval_list(op, base, top, at, d, f, list, env, site),
            _ => unreachable!("not a direct eval op"),
        }
    }

    /// Roots `closure` and `caller_this` at `eval_base..eval_base + 2` before preparing the direct-eval frame.
    #[cold]
    pub(super) fn prepare_eval_frame(&self, next: &Loaded, eval_base: usize, top: usize, depth: usize) -> Result<usize, Halt> {
        self.store.set_top(eval_base + 2);
        match self.prepare(next, None, eval_base, 0, false, depth) {
            Ok(end) => Ok(end),
            Err(e) => {
                self.store.set_top(top);
                Err(e)
            }
        }
    }

    /// Allocates a 1-slot heap `Env` inside `outer` whose slot 0 holds a null-prototype object for sloppy direct `eval` `var`s.
    #[cold]
    pub(super) fn eval_var_env(&self, r: &[Cell<S::V>; NEAR], d: u8, outer: u8) -> Result<(), Halt> {
        let env = self.store.new_env(&r[usize::from(outer)], 1).map_err(OutOfMemory::halt)?;
        r[usize::from(d)].set(env);
        let cx = Scope::open(self);
        let null = cx.null();
        let obj = cx.object_with(null, Class::Ordinary, 0)?;
        self.store.env_set(r[usize::from(d)].get(), 0, 0, cx.peek(obj));
        Ok(())
    }

    /// `true` iff `o` has an own property `name`.
    #[cold]
    pub(super) fn has_own_prop(&self, r: &[Cell<S::V>; NEAR], d: u8, o: u8, name: u16, at: &Loaded) {
        let key = at.consts[usize::from(name)].key;
        let has = self.store.own(r[usize::from(o)].get(), key).is_some();
        r[usize::from(d)].set(S::V::bool(has));
    }

    /// Declares configurable own data property `name: undefined` on sloppy direct `eval`'s dynamic `var` object `o` if absent.
    #[cold]
    pub(super) fn declare_eval_var(&self, r: &[Cell<S::V>; NEAR], o: u8, name: u16, at: &Loaded) -> Result<(), Halt> {
        let key = at.consts[usize::from(name)].key;
        if self.store.own(r[usize::from(o)].get(), key).is_none() {
            let cx = Scope::open(self);
            let obj = cx.root(r[usize::from(o)].get())?;
            let undef = cx.undefined();
            cx.define(obj, key, undef, Attrs::DATA)?;
        }
        Ok(())
    }

    /// Prepares `Op::DirectEval { d, w, argc, env, site }`: returns `Some((loaded_id, eval_base))` to push an eval frame.
    #[cold]
    #[allow(clippy::too_many_arguments)]
    fn direct_eval(&self, op: &Op, base: usize, top: usize, at: &Loaded, d: u8, w: u8, argc: u8, env: u8, site: u16) -> Result<Option<(u32, usize)>, Halt> {
        let registers = self.store.registers();
        let callee = registers[base + usize::from(w)].get();
        let intrinsic_eval = registers[kept::EVAL].get();
        if intrinsic_eval.is_undefined() || callee.bits() != intrinsic_eval.bits() {
            let _frame = self.accessor_frame(at, op);
            let value = self.call_window(base + usize::from(w), usize::from(argc), false)?;
            self.store.registers()[base + usize::from(d)].set(value);
            return Ok(None);
        }
        if argc == 0 {
            registers[base + usize::from(d)].set(S::V::undefined());
            return Ok(None);
        }
        let arg0 = registers[base + usize::from(w) + 2].get();
        self.setup_direct_eval(base, top, at, d, arg0, env, site)
    }

    /// Prepares `Op::DirectEvalList { d, f, list, env, site }` (`eval(...args)`).
    #[cold]
    #[allow(clippy::too_many_arguments)]
    fn direct_eval_list(&self, op: &Op, base: usize, top: usize, at: &Loaded, d: u8, f: u8, list: u8, env: u8, site: u16) -> Result<Option<(u32, usize)>, Halt> {
        let registers = self.store.registers();
        let callee = registers[base + usize::from(f)].get();
        let intrinsic_eval = registers[kept::EVAL].get();
        if intrinsic_eval.is_undefined() || callee.bits() != intrinsic_eval.bits() {
            let _frame = self.accessor_frame(at, op);
            let value = self.call_list(
                &registers[base + usize::from(f)],
                &registers[base + usize::from(f) + 1],
                &registers[base + usize::from(list)],
            )?;
            self.store.registers()[base + usize::from(d)].set(value);
            return Ok(None);
        }
        let arr = registers[base + usize::from(list)].get();
        let len = self.store.length(arr);
        if len == 0 {
            registers[base + usize::from(d)].set(S::V::undefined());
            return Ok(None);
        }
        let arg0 = self.get(&registers[base + usize::from(list)], Key::Index(0))?;
        self.setup_direct_eval(base, top, at, d, arg0, env, site)
    }

    #[cold]
    #[allow(clippy::too_many_arguments)]
    fn setup_direct_eval(&self, base: usize, top: usize, at: &Loaded, d: u8, arg0: S::V, env: u8, site: u16) -> Result<Option<(u32, usize)>, Halt> {
        if arg0.kind() != Kind::String {
            self.store.registers()[base + usize::from(d)].set(arg0);
            return Ok(None);
        }
        let source = self.store.with_string(arg0, |units| String::from_utf16_lossy(units));
        let eval_site = &at.f.eval_sites[usize::from(site)];
        let func = self.compile_text(|stack| compile_direct_eval(&source, eval_site, stack)).map_err(|e| match e {
            CompileError::Syntax(msg) => self.error(ErrorKind::Syntax, &msg),
            CompileError::TooDeep => self.error(ErrorKind::Range, "Maximum call stack size exceeded"),
            CompileError::TooLarge => self.error(ErrorKind::Range, "Script too large"),
            CompileError::Unsupported(what) => Halt::Unsupported(what),
        })?;
        let eval_origin = ScriptOrigin { name: Rc::from(""), withheld: at.origin.withheld };
        let loaded_id = self.load_with_origin(&func, eval_origin).map_err(|_| self.error(ErrorKind::Range, "Script load failed"))?;
        let registers = self.store.registers();
        if top + 2 + RESERVE > registers.len() {
            return Err(Halt::Unsupported("a register stack this small"));
        }
        let closure = self
            .store
            .new_function(
                loaded_id,
                &registers[base + usize::from(env)],
                None,
                &registers[intrinsic::FUNCTION_PROTO],
            )
            .map_err(OutOfMemory::halt)?;
        // Re-read caller's `this` AFTER allocation so GC moves are reflected.
        let caller_this = self.store.registers()[base + 1].get();
        let registers = self.store.registers();
        registers[top].set(closure);
        registers[top + 1].set(caller_this);
        Ok(Some((loaded_id, top)))
    }
}
