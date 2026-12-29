//! Realm initialization and cross-realm call transitions for `Vm`.
use super::*;

impl<S: Store> Vm<S> {
    pub(crate) fn init_realm(&self, realm_id: u32, first: bool) -> Result<(), Halt> {
        use intrinsic::*;
        let registers = self.store.registers();
        assert!(registers.len() >= FLOOR + NEAR + RESERVE, "a register stack this small");
        if first {
            registers[..FLOOR].iter().for_each(|r| r.set(S::V::undefined()));
            self.store.set_top(FLOOR);
        }
        let oom = |e: OutOfMemory| e.halt();
        registers[OBJECT_PROTO].set(S::V::null());
        registers[OBJECT_PROTO].set(self.store.new_object(&registers[OBJECT_PROTO], Class::Ordinary, 0).map_err(oom)?);
        let cx = Scope::open(self);
        if first {
            // The well-known symbols before any other, so that each has the number its key is written with.
            for (i, name) in Key::WELL_KNOWN.iter().enumerate() {
                let each = cx.child();
                let symbol = each.symbol(each.string(&format!("Symbol.{name}"))?)?;
                assert_eq!(each.to_key(symbol)?, Key::Symbol(i as u32), "a store numbers its symbols from 0");
            }
        }
        let nothing = cx.function_with("", 0, nothing::<S>, false, cx.at(OBJECT_PROTO))?;
        registers[FUNCTION_PROTO].set(cx.peek(nothing));
        // Nothing can change it: one per realm, and a program may hold it.
        let thrower = cx.function_with("", 0, throw_type_error::<S>, false, cx.at(FUNCTION_PROTO))?;
        cx.define(thrower, names::LENGTH, cx.int(0), Attrs::NONE)?;
        cx.define(thrower, names::NAME, cx.key_value(names::EMPTY)?, Attrs::NONE)?;
        cx.prevent_extensions(thrower)?;
        registers[THROW_TYPE_ERROR].set(cx.peek(thrower));
        let getter = cx.function_with("", 0, stack_not_built::<S>, false, cx.at(FUNCTION_PROTO))?;
        registers[STACK_GETTER].set(cx.peek(getter));
        let setter = cx.function_with("", 1, stack_not_built::<S>, false, cx.at(FUNCTION_PROTO))?;
        registers[STACK_SETTER].set(cx.peek(setter));
        let absent = cx.function_with("", 0, not_built::<S>, false, cx.at(FUNCTION_PROTO))?;
        registers[NOT_BUILT].set(cx.peek(absent));
        let values = cx.function_with("values", 0, values_not_built::<S>, false, cx.at(FUNCTION_PROTO))?;
        registers[ARRAY_VALUES].set(cx.peek(values));
        registers[GLOBAL].set(self.store.new_object(&registers[OBJECT_PROTO], Class::Global, 1).map_err(oom)?);
        self.store.set_slot(registers[GLOBAL].get(), 0, S::V::int32(realm_id as i32));
        for (at, class) in [(ARRAY_PROTO, Class::Array), (SYMBOL_PROTO, Class::Ordinary), (BIGINT_PROTO, Class::Ordinary)] {
            registers[at].set(self.store.new_object(&registers[OBJECT_PROTO], class, 0).map_err(oom)?);
        }
        for (at, class, value) in [
            (STRING_PROTO, Class::String, cx.key_value(names::EMPTY)?),
            (NUMBER_PROTO, Class::Number, cx.int(0)),
            (BOOLEAN_PROTO, Class::Boolean, cx.boolean(false)),
        ] {
            registers[at].set(self.store.new_object(&registers[OBJECT_PROTO], class, 1).map_err(oom)?);
            self.store.set_slot(registers[at].get(), 0, cx.peek(value));
        }
        for (i, kind) in ErrorKind::ALL.into_iter().enumerate() {
            let parent = if i == 0 { OBJECT_PROTO } else { ERROR_PROTO };
            registers[ERROR_PROTO + i].set(self.store.new_object(&registers[parent], Class::Ordinary, 0).map_err(oom)?);
            let proto = cx.at(ERROR_PROTO + i);
            cx.define(proto, names::NAME, cx.string(kind.name())?, Attrs::HIDDEN)?;
            cx.define(proto, names::MESSAGE, cx.key_value(names::EMPTY)?, Attrs::HIDDEN)?;
        }
        let global = cx.at(GLOBAL);
        cx.define(global, names::GLOBAL_THIS, global, Attrs::HIDDEN)?;
        cx.define(global, names::INFINITY, cx.number(f64::INFINITY), Attrs::NONE)?;
        cx.define(global, names::NAN, cx.number(f64::NAN), Attrs::NONE)?;
        cx.define(global, names::UNDEFINED, cx.undefined(), Attrs::NONE)?;
        // A shell assigns `print`, so it is enumerable.
        cx.define(global, names::PRINT, cx.function("print", 0, print::<S>)?, Attrs::DATA)?;
        Ok(())
    }

    /// Executes global read/write/declaration slow paths and classic-script global lexical ops.
    pub(super) fn global_op(&self, op: &Op, r: &[Cell<S::V>; NEAR], at: &Loaded) -> Result<(), Halt> {
        let store = &self.store;
        let registers = store.registers();
        let global = &registers[intrinsic::GLOBAL];
        match *op {
            Op::LoadGlobal { d, name, fb: _ } | Op::LoadGlobalOrUndefined { d, name, fb: _ } => {
                let k = at.consts[usize::from(name)];
                let mut v = store.global_get(k.global);
                if v.kind() == Kind::Hole {
                    if matches!(store.global_lex_status(k.global), 1 | 3) {
                        return Err(self.not_initialised(at, name));
                    }
                    if self.has(global.get(), k.key)? {
                        v = self.get(global, k.key)?;
                    } else if matches!(*op, Op::LoadGlobal { .. }) {
                        return Err(self.error_named(ErrorKind::Reference, at, name, "is not defined"));
                    } else {
                        v = S::V::undefined();
                    }
                }
                r[usize::from(d)].set(v);
            }
            Op::StoreGlobal { name, a, fb: _ } | Op::StoreGlobalStrict { name, a, fb: _ } => {
                let k = at.consts[usize::from(name)];
                if !store.global_put(k.global, r[usize::from(a)].get()) {
                    match store.global_lex_status(k.global) {
                        1 => return Err(self.not_initialised(at, name)),
                        2 | 3 => return Err(self.error(ErrorKind::Type, "Assignment to constant variable.")),
                        _ => {}
                    }
                    let strict = matches!(*op, Op::StoreGlobalStrict { .. });
                    if strict && !self.has(global.get(), k.key)? {
                        return Err(self.error_named(ErrorKind::Reference, at, name, "is not defined"));
                    }
                    self.assign(global, k.key, &r[usize::from(a)], strict)?;
                }
            }
            Op::DeclareVar { name } => {
                let k = at.consts[usize::from(name)];
                if !store.global_has_lex(k.global) && store.own(global.get(), k.key).is_none() {
                    self.declare(global, k.key, None, !at.f.flags.script)?;
                }
            }
            Op::StoreGlobalVar { name, a } => {
                let k = at.consts[usize::from(name)];
                if !store.global_has_lex(k.global) {
                    self.assign(global, k.key, &r[usize::from(a)], false)?;
                }
            }
            Op::DeclareFunction { name, a } => {
                let k = at.consts[usize::from(name)];
                let fits = match store.own(global.get(), k.key) {
                    None => true,
                    Some(p) => p.attrs.configurable() || p.attrs == Attrs::WRITABLE.with(Attrs::ENUMERABLE),
                };
                if !fits {
                    return Err(self.unworded(ErrorKind::Type, "cannot be redefined"));
                }
                self.declare(global, k.key, Some(&r[usize::from(a)]), !at.f.flags.script)?;
            }
            Op::CheckGlobalLex { name } => {
                let k = at.consts[usize::from(name)];
                if store.global_has_lex(k.global)
                    || store.own(global.get(), k.key).is_some_and(|p| !p.attrs.configurable())
                {
                    return Err(self.already_declared(at, name));
                }
            }
            Op::CheckGlobalVar { name, func } => {
                let k = at.consts[usize::from(name)];
                if store.global_has_lex(k.global) {
                    return Err(self.already_declared(at, name));
                }
                if func != 0 {
                    let fits = match store.own(global.get(), k.key) {
                        None => true,
                        Some(p) => p.attrs.configurable() || p.attrs == Attrs::WRITABLE.with(Attrs::ENUMERABLE),
                    };
                    if !fits {
                        return Err(self.unworded(ErrorKind::Type, "cannot be redefined"));
                    }
                }
            }
            Op::DeclareGlobalLex { name, immutable } => {
                let k = at.consts[usize::from(name)];
                store.global_declare_lex(k.global, immutable != 0);
            }
            Op::InitGlobalLex { name, a } => {
                let k = at.consts[usize::from(name)];
                store.global_init_lex(k.global, r[usize::from(a)].get());
            }
            Op::DeleteGlobal { d, name } => {
                let k = at.consts[usize::from(name)];
                let deleted = if store.global_has_lex(k.global) {
                    false
                } else {
                    self.delete_from(global, k.key, at.f.flags.strict)?
                };
                r[usize::from(d)].set(S::V::bool(deleted));
            }
            _ => unreachable!("not a global op"),
        }
        Ok(())
    }

    fn already_declared(&self, at: &Loaded, name: u16) -> Halt {
        self.error(ErrorKind::Syntax, &format!("Identifier '{}' has already been declared", Self::name_at(at, name)))
    }

    /// Prepares a script call frame in place when the caller has no far registers, or above `top` when `far > 0`
    /// so the callee cannot overwrite live far locals in `base + near..top`.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare_script_call(
        &self,
        caller_far: u16,
        callee_realm: u16,
        next: &Loaded,
        this: Option<S::V>,
        from: usize,
        top: usize,
        argc: usize,
        construct: bool,
        depth: usize,
    ) -> Result<(usize, usize, u16), Halt> {
        if caller_far > 0 {
            return self.prepare_far_call(callee_realm, next, this, from, top, argc, construct, depth);
        }
        let (end, caller_realm) = self.prepare_in_realm(callee_realm, next, this, from, argc, construct, depth)?;
        Ok((from, end, caller_realm))
    }

    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn prepare_far_call(
        &self,
        callee_realm: u16,
        next: &Loaded,
        this: Option<S::V>,
        from: usize,
        top: usize,
        argc: usize,
        construct: bool,
        depth: usize,
    ) -> Result<(usize, usize, u16), Halt> {
        let registers = self.store.registers();
        let needed = argc + 2;
        if top + needed + RESERVE > registers.len() {
            return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
        }
        for i in 0..needed {
            registers[top + i].set(registers[from + i].get());
        }
        self.store.set_top(top + needed);
        match self.prepare_in_realm(callee_realm, next, this, top, argc, construct, depth) {
            Ok((end, caller_realm)) => Ok((top, end, caller_realm)),
            Err(e) => {
                self.store.set_top(top);
                Err(e)
            }
        }
    }
}

#[inline(always)]
pub(super) fn sync_realm<S: Store>(store: &S, realm: u16) {
    if store.active_realm() as u16 != realm {
        switch_realm_cold(store, u32::from(realm));
    }
}

#[cold]
#[inline(never)]
pub(super) fn switch_realm_cold<S: Store>(store: &S, realm: u32) {
    store.switch_realm(realm);
}
