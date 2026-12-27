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

    #[cold]
    #[inline(never)]
    pub(super) fn prepare_cross_realm(
        &self,
        caller_realm: u32,
        callee_realm: u32,
        next: &Loaded,
        this: Option<S::V>,
        from: usize,
        argc: usize,
        construct: bool,
        depth: usize,
    ) -> Result<(usize, u32), Halt> {
        self.store.switch_realm(callee_realm);
        match self.prepare(next, this, from, argc, construct, depth) {
            Ok(end) => Ok((end, caller_realm)),
            Err(e) => {
                self.store.switch_realm(caller_realm);
                Err(e)
            }
        }
    }
}

#[inline(always)]
pub(super) fn sync_realm<S: Store>(store: &S, realm: u32) {
    if store.active_realm() != realm {
        switch_realm_cold(store, realm);
    }
}

#[cold]
#[inline(never)]
fn switch_realm_cold<S: Store>(store: &S, realm: u32) {
    store.switch_realm(realm);
}
