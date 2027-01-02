//! Proxy exotic objects: all thirteen internal methods, trap invariant checks, and revocation.
mod error;

pub use error::Refusal;
use crate::interp::{truthy, Failure, Halt, Vm};
use crate::registers::intrinsic;
use crate::runtime::{Descriptor, Found};
use crate::scope::{Args, Local, Scope};
use crate::store::{names, Attrs, Class, ErrorKind, Key, Kind, OutOfMemory, Own, Store, Word};
use std::cell::Cell;
use std::collections::HashSet;

pub(crate) const TARGET: u8 = 0;
pub(crate) const HANDLER: u8 = 1;
pub(crate) const SLOTS: u8 = 2;

/// Maximum proxy-without-trap chain steps before throwing a `RangeError`.
const MAX_CHAIN: usize = 10_000;

type R<T> = Result<T, Halt>;

impl<S: Store> Vm<S> {
    /// Creates a `Proxy` exotic object wrapping `target` with `handler`.
    pub(crate) fn new_proxy<'s>(&self, cx: &'s Scope<'_, S>, target: Local, handler: Local) -> R<Local<'s>> {
        if !cx.is_object(target) || !cx.is_object(handler) {
            return Err(self.error(ErrorKind::Type, "Cannot create proxy with a non-object as target or handler"));
        }
        let raw = if cx.is_callable(target) {
            let n = if cx.is_constructor(target) {
                *self.proxy_construct.get_or_init(|| self.native(proxy_call::<S>, "", true, false))
            } else {
                *self.proxy_apply.get_or_init(|| self.native(proxy_call::<S>, "", false, false))
            };
            self.store.new_native_as(n, cx.cell(cx.null())?, Class::Proxy, SLOTS).map_err(OutOfMemory::halt)?
        } else {
            self.store.new_object(cx.cell(cx.null())?, Class::Proxy, SLOTS).map_err(OutOfMemory::halt)?
        };
        let proxy = cx.root(raw)?;
        cx.set_slot(proxy, TARGET, target);
        cx.set_slot(proxy, HANDLER, handler);
        Ok(proxy)
    }

    /// Revokes a `Class::Proxy`, clearing its target and handler slots to `null`.
    pub(crate) fn revoke_proxy(&self, proxy: S::V) {
        debug_assert_eq!(self.store.class(proxy), Class::Proxy);
        self.store.set_slot(proxy, TARGET, S::V::null());
        self.store.set_slot(proxy, HANDLER, S::V::null());
    }

    /// `GetPrototypeFromConstructor` for a script constructor's `new.target`. Script functions that construct have a plain
    /// one of their own; a proxy is asked for it, and a bound function may have a getter or inherit it.
    pub(crate) fn construct_proto(&self, target: S::V) -> R<S::V> {
        if self.store.class(target) != Class::Proxy {
            if let Some(own) = self.store.own(target, names::PROTOTYPE).filter(|p| !p.attrs.accessor()) {
                return Ok(own.value);
            }
        }
        let _frame = self.origin.enter_aside();
        let registers = self.store.registers();
        let cx = Scope::open(self);
        let saved = cx.root(registers[intrinsic::SCRATCH].get())?;
        let rooted = cx.root(target)?;
        let res = self.get(cx.cell(rooted)?, names::PROTOTYPE);
        registers[intrinsic::SCRATCH].set(cx.peek(saved));
        res
    }

    fn proxy_parts(&self, proxy: S::V, trap: &str) -> R<(S::V, S::V)> {
        let handler = self.store.slot(proxy, HANDLER);
        if handler.is_nullish() {
            return Err(self.error(ErrorKind::Type, &format!("Cannot perform '{trap}' on a proxy that has been revoked")));
        }
        Ok((self.store.slot(proxy, TARGET), handler))
    }

    fn proxy_trap<'s>(&self, cx: &'s Scope<'_, S>, handler: Local<'s>, key: Key, trap: &str) -> R<Option<Local<'s>>> {
        let f = cx.get(handler, key)?;
        if cx.is_nullish(f) {
            return Ok(None);
        }
        if !cx.is_callable(f) {
            return Err(self.proxy_trap_not_callable(trap, cx.peek(f), cx.peek(handler)));
        }
        Ok(Some(f))
    }

    /// `[[GetPrototypeOf]]` for any object (handles Proxy).
    pub(crate) fn proto_of(&self, object: S::V) -> R<S::V> {
        let mut o = object;
        let mut steps = 0;
        loop {
            if self.store.class(o) != Class::Proxy {
                return Ok(self.store.proto(o));
            }
            steps += 1;
            if steps > MAX_CHAIN || self.too_deep() {
                return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
            }
            self.charge(1)?;
            let (raw_target, raw_handler) = self.proxy_parts(o, "getPrototypeOf")?;
            let cx = Scope::open(self);
            let (target, handler) = (cx.root(raw_target)?, cx.root(raw_handler)?);
            let Some(trap) = self.proxy_trap(&cx, handler, names::GET_PROTOTYPE_OF, "getPrototypeOf")? else {
                o = cx.peek(target);
                continue;
            };
            let res = cx.call(trap, handler, &[target])?;
            let rv = cx.peek(res);
            if !rv.is_object() && rv.kind() != Kind::Null {
                return Err(self.error(ErrorKind::Type, "'getPrototypeOf' on proxy: trap returned neither object nor null"));
            }
            if self.is_extensible_obj(cx.cell(target)?)? {
                return Ok(cx.peek(res));
            }
            let target_proto = self.proto_of(cx.peek(target))?;
            if cx.peek(res).bits() != target_proto.bits() {
                return Err(self.error(ErrorKind::Type, "'getPrototypeOf' on proxy: proxy target is non-extensible but the trap did not return its actual prototype"));
            }
            return Ok(cx.peek(res));
        }
    }

    /// `[[SetPrototypeOf]]` for any object (handles Proxy).
    pub(crate) fn set_proto_obj(&self, object: &Cell<S::V>, proto: &Cell<S::V>) -> R<bool> {
        if self.store.class(object.get()) == Class::Proxy {
            return self.proxy_set_proto(object, proto);
        }
        let (o, p_val) = (object.get(), proto.get());
        if self.store.proto(o).bits() == p_val.bits() {
            return Ok(true);
        }
        if o.bits() == self.store.registers()[intrinsic::OBJECT_PROTO].get().bits() {
            self.around.refusal.set(Some(Refusal::ImmutablePrototype));
            return Ok(false);
        }
        if !self.store.extensible(o) {
            self.around.refusal.set(Some(Refusal::NotExtensible));
            return Ok(false);
        }
        let mut cur = p_val;
        while cur.is_object() {
            if cur.bits() == o.bits() {
                self.around.refusal.set(Some(Refusal::CyclicPrototype));
                return Ok(false);
            }
            if self.store.class(cur) == Class::Proxy {
                break;
            }
            cur = self.store.proto(cur);
        }
        self.store.set_proto(o, p_val);
        Ok(true)
    }

    #[inline(never)]
    fn proxy_set_proto(&self, proxy: &Cell<S::V>, proto: &Cell<S::V>) -> R<bool> {
        if self.too_deep() {
            return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
        }
        let (raw_target, raw_handler) = self.proxy_parts(proxy.get(), "setPrototypeOf")?;
        let cx = Scope::open(self);
        let (target, handler, p) = (cx.root(raw_target)?, cx.root(raw_handler)?, cx.root(proto.get())?);
        let Some(trap) = self.proxy_trap(&cx, handler, names::SET_PROTOTYPE_OF, "setPrototypeOf")? else {
            return self.set_proto_obj(cx.cell(target)?, cx.cell(p)?);
        };
        let res = cx.call(trap, handler, &[target, p])?;
        if !truthy(&self.store, cx.peek(res)) {
            self.around.refusal.set(Some(Refusal::TrapFalsish { trap: "setPrototypeOf", key: None }));
            return Ok(false);
        }
        if self.is_extensible_obj(cx.cell(target)?)? {
            return Ok(true);
        }
        let target_proto = self.proto_of(cx.peek(target))?;
        if cx.peek(p).bits() != target_proto.bits() {
            return Err(self.error(ErrorKind::Type, "'setPrototypeOf' on proxy: trap returned truish for setting a new prototype on the non-extensible proxy target"));
        }
        Ok(true)
    }

    /// `[[IsExtensible]]` for any object (handles Proxy).
    pub(crate) fn is_extensible_obj(&self, object: &Cell<S::V>) -> R<bool> {
        if self.store.class(object.get()) != Class::Proxy {
            return Ok(self.store.extensible(object.get()));
        }
        if self.too_deep() {
            return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
        }
        let (raw_target, raw_handler) = self.proxy_parts(object.get(), "isExtensible")?;
        let cx = Scope::open(self);
        let (target, handler) = (cx.root(raw_target)?, cx.root(raw_handler)?);
        let Some(trap) = self.proxy_trap(&cx, handler, names::IS_EXTENSIBLE, "isExtensible")? else {
            return self.is_extensible_obj(cx.cell(target)?);
        };
        let res = truthy(&self.store, cx.peek(cx.call(trap, handler, &[target])?));
        let target_ext = self.is_extensible_obj(cx.cell(target)?)?;
        if res != target_ext {
            return Err(self.error(ErrorKind::Type, &format!("'isExtensible' on proxy: trap result does not reflect extensibility of proxy target (which is '{target_ext}')")));
        }
        Ok(res)
    }

    /// `[[PreventExtensions]]` for any object (handles Proxy).
    pub(crate) fn prevent_extensions_obj(&self, object: &Cell<S::V>) -> R<bool> {
        let o = object.get();
        if self.store.class(o) == Class::Proxy {
            return self.proxy_prevent_extensions(object);
        }
        if self.store.class(o).element_size().is_some()
            && self.store.bytes_info(self.store.slot(o, crate::typed::slots::BYTES)).maximum.is_some()
        {
            return Ok(false);
        }
        self.store.prevent_extensions(o);
        Ok(true)
    }

    #[inline(never)]
    fn proxy_prevent_extensions(&self, proxy: &Cell<S::V>) -> R<bool> {
        if self.too_deep() {
            return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
        }
        let (raw_target, raw_handler) = self.proxy_parts(proxy.get(), "preventExtensions")?;
        let cx = Scope::open(self);
        let (target, handler) = (cx.root(raw_target)?, cx.root(raw_handler)?);
        let Some(trap) = self.proxy_trap(&cx, handler, names::PREVENT_EXTENSIONS, "preventExtensions")? else {
            return self.prevent_extensions_obj(cx.cell(target)?);
        };
        let res = truthy(&self.store, cx.peek(cx.call(trap, handler, &[target])?));
        if !res {
            self.around.refusal.set(Some(Refusal::TrapFalsish { trap: "preventExtensions", key: None }));
        } else if self.is_extensible_obj(cx.cell(target)?)? {
            return Err(self.error(ErrorKind::Type, "'preventExtensions' on proxy: trap returned truish but the proxy target is extensible"));
        }
        Ok(res)
    }

    /// `IsArray`: iteratively unwraps proxies, throwing on a revoked proxy with `op` as the operation name.
    pub(crate) fn is_array_for(&self, value: S::V, op: &str) -> R<bool> {
        let mut v = value;
        loop {
            if !v.is_object() {
                return Ok(false);
            }
            match self.store.class(v) {
                Class::Array => return Ok(true),
                Class::Proxy => {
                    self.charge(1)?;
                    let (target, _) = self.proxy_parts(v, op)?;
                    v = target;
                }
                _ => return Ok(false),
            }
        }
    }

    pub(crate) fn is_array_val(&self, value: S::V) -> R<bool> {
        self.is_array_for(value, "IsArray")
    }

    #[inline(never)]
    pub(crate) fn proxy_get(&self, proxy: S::V, key: Key, receiver: &Cell<S::V>) -> R<S::V> {
        if matches!(key, Key::Private(_)) {
            return Ok(S::V::undefined());
        }
        let mut o = proxy;
        let mut steps = 0;
        loop {
            steps += 1;
            if steps > MAX_CHAIN || self.too_deep() {
                return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
            }
            self.charge(1)?;
            let (raw_target, raw_handler) = self.proxy_parts(o, "get")?;
            let cx = Scope::open(self);
            let (target, handler) = (cx.root(raw_target)?, cx.root(raw_handler)?);
            let Some(trap) = self.proxy_trap(&cx, handler, names::GET, "get")? else {
                let t = cx.peek(target);
                if self.store.class(t) == Class::Proxy {
                    o = t;
                    continue;
                }
                return self.get_from(t, key, receiver);
            };
            let key_val = cx.key_value(key)?;
            let recv = cx.root(receiver.get())?;
            let res = cx.call(trap, handler, &[target, key_val, recv])?;
            let t = cx.peek(target);
            let target_own = if self.store.class(t) == Class::Ordinary {
                self.store.own(t, key)
            } else {
                self.own_property(cx.cell(target)?, key)?
            };
            if let Some(own) = target_own {
                if !own.attrs.configurable() {
                    if !own.attrs.accessor() && !own.attrs.writable() && !self.same_value(cx.peek(res), own.value)? {
                        let k = self.proxy_key_text(key);
                        let (exp, got) = (self.proxy_val_text(own.value), self.proxy_val_text(cx.peek(res)));
                        return Err(self.error(ErrorKind::Type, &format!("'get' on proxy: property '{k}' is a read-only and non-configurable data property on the proxy target but the proxy did not return its actual value (expected '{exp}' but got '{got}')")));
                    }
                    if own.attrs.accessor() && own.value.is_undefined() && !cx.is_undefined(res) {
                        let (k, got) = (self.proxy_key_text(key), self.proxy_val_text(cx.peek(res)));
                        return Err(self.error(ErrorKind::Type, &format!("'get' on proxy: property '{k}' is a non-configurable accessor property on the proxy target and does not have a getter function, but the trap did not return 'undefined' (got '{got}')")));
                    }
                }
            }
            return Ok(cx.peek(res));
        }
    }

    #[inline(never)]
    pub(crate) fn proxy_set(&self, proxy: &Cell<S::V>, key: Key, value: &Cell<S::V>, receiver: &Cell<S::V>) -> R<bool> {
        if matches!(key, Key::Private(_)) {
            return Ok(false);
        }
        if self.too_deep() {
            return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
        }
        let (raw_target, raw_handler) = self.proxy_parts(proxy.get(), "set")?;
        let cx = Scope::open(self);
        let (target, handler) = (cx.root(raw_target)?, cx.root(raw_handler)?);
        let Some(trap) = self.proxy_trap(&cx, handler, names::SET, "set")? else {
            return self.set(cx.cell(target)?, key, value, receiver);
        };
        let key_val = cx.key_value(key)?;
        let (val, recv) = (cx.root(value.get())?, cx.root(receiver.get())?);
        let res = truthy(&self.store, cx.peek(cx.call(trap, handler, &[target, key_val, val, recv])?));
        if !res {
            self.around.refusal.set(Some(Refusal::TrapFalsish { trap: "set", key: Some(key) }));
            return Ok(false);
        }
        let t = cx.peek(target);
        let target_own = if self.store.class(t) == Class::Ordinary {
            self.store.own(t, key)
        } else {
            self.own_property(cx.cell(target)?, key)?
        };
        if let Some(own) = target_own {
            if !own.attrs.configurable() {
                let k = self.proxy_key_text(key);
                if !own.attrs.accessor() && !own.attrs.writable() && !self.same_value(cx.peek(val), own.value)? {
                    return Err(self.error(ErrorKind::Type, &format!("'set' on proxy: trap returned truish for property '{k}' which exists in the proxy target as a non-configurable and non-writable data property with a different value")));
                }
                if own.attrs.accessor() && own.setter.is_undefined() {
                    return Err(self.error(ErrorKind::Type, &format!("'set' on proxy: trap returned truish for property '{k}' which exists in the proxy target as a non-configurable and non-writable accessor property without a setter")));
                }
            }
        }
        Ok(true)
    }

    #[inline(never)]
    pub(crate) fn proxy_has(&self, proxy: S::V, key: Key) -> R<bool> {
        if matches!(key, Key::Private(_)) {
            return Ok(false);
        }
        let mut o = proxy;
        let mut steps = 0;
        loop {
            steps += 1;
            if steps > MAX_CHAIN || self.too_deep() {
                return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
            }
            self.charge(1)?;
            let (raw_target, raw_handler) = self.proxy_parts(o, "has")?;
            let cx = Scope::open(self);
            let (target, handler) = (cx.root(raw_target)?, cx.root(raw_handler)?);
            let Some(trap) = self.proxy_trap(&cx, handler, names::HAS, "has")? else {
                let t = cx.peek(target);
                if self.store.class(t) == Class::Proxy {
                    o = t;
                    continue;
                }
                return self.has(t, key);
            };
            let key_val = cx.key_value(key)?;
            let res = truthy(&self.store, cx.peek(cx.call(trap, handler, &[target, key_val])?));
            if !res {
                if let Some(own) = self.own_property(cx.cell(target)?, key)? {
                    let k = self.proxy_key_text(key);
                    if !own.attrs.configurable() {
                        return Err(self.error(ErrorKind::Type, &format!("'has' on proxy: trap returned falsish for property '{k}' which exists in the proxy target as non-configurable")));
                    }
                    if !self.is_extensible_obj(cx.cell(target)?)? {
                        return Err(self.error(ErrorKind::Type, &format!("'has' on proxy: trap returned falsish for property '{k}' but the proxy target is not extensible")));
                    }
                }
            }
            return Ok(res);
        }
    }

    #[inline(never)]
    pub(crate) fn proxy_delete(&self, proxy: &Cell<S::V>, key: Key) -> R<bool> {
        if matches!(key, Key::Private(_)) {
            return Ok(true);
        }
        if self.too_deep() {
            return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
        }
        let (raw_target, raw_handler) = self.proxy_parts(proxy.get(), "deleteProperty")?;
        let cx = Scope::open(self);
        let (target, handler) = (cx.root(raw_target)?, cx.root(raw_handler)?);
        let Some(trap) = self.proxy_trap(&cx, handler, names::DELETE_PROPERTY, "deleteProperty")? else {
            return self.delete(cx.cell(target)?, key);
        };
        let key_val = cx.key_value(key)?;
        let res = truthy(&self.store, cx.peek(cx.call(trap, handler, &[target, key_val])?));
        if !res {
            self.around.refusal.set(Some(Refusal::TrapFalsish { trap: "deleteProperty", key: Some(key) }));
            return Ok(false);
        }
        if let Some(own) = self.own_property(cx.cell(target)?, key)? {
            let k = self.proxy_key_text(key);
            if !own.attrs.configurable() {
                return Err(self.error(ErrorKind::Type, &format!("'deleteProperty' on proxy: trap returned truish for property '{k}' which is non-configurable in the proxy target")));
            }
            if !self.is_extensible_obj(cx.cell(target)?)? {
                return Err(self.error(ErrorKind::Type, &format!("'deleteProperty' on proxy: trap returned truish for property '{k}' but the proxy target is non-extensible")));
            }
        }
        Ok(true)
    }

    #[inline(never)]
    pub(crate) fn proxy_own_property(&self, proxy: &Cell<S::V>, key: Key) -> R<Option<Own<S::V>>> {
        if matches!(key, Key::Private(_)) {
            return Ok(None);
        }
        if self.too_deep() {
            return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
        }
        let (raw_target, raw_handler) = self.proxy_parts(proxy.get(), "getOwnPropertyDescriptor")?;
        let cx = Scope::open(self);
        let (target, handler) = (cx.root(raw_target)?, cx.root(raw_handler)?);
        let Some(trap) = self.proxy_trap(&cx, handler, names::GET_OWN_PROPERTY_DESCRIPTOR, "getOwnPropertyDescriptor")? else {
            return self.own_property(cx.cell(target)?, key);
        };
        let key_val = cx.key_value(key)?;
        let res = cx.call(trap, handler, &[target, key_val])?;
        let k = self.proxy_key_text(key);
        if !cx.is_object(res) && !cx.is_undefined(res) {
            return Err(self.error(ErrorKind::Type, &format!("'getOwnPropertyDescriptor' on proxy: trap returned neither object nor undefined for property '{k}'")));
        }
        if self.is_absent_stored(cx.peek(target), key) {
            return Err(Halt::Unsupported("the descriptor of a built-in that is not there yet"));
        }
        let target_desc = self.own_property(cx.cell(target)?, key)?;
        let target_val = target_desc.map(|t| cx.root(t.value)).transpose()?;
        let target_set = target_desc.map(|t| cx.root(t.setter)).transpose()?;
        if cx.is_undefined(res) {
            if let Some(t) = target_desc {
                if !t.attrs.configurable() {
                    return Err(self.error(ErrorKind::Type, &format!("'getOwnPropertyDescriptor' on proxy: trap returned undefined for property '{k}' which is non-configurable in the proxy target")));
                }
                if !self.is_extensible_obj(cx.cell(target)?)? {
                    return Err(self.error(ErrorKind::Type, &format!("'getOwnPropertyDescriptor' on proxy: trap returned undefined for property '{k}' which exists in the non-extensible proxy target")));
                }
            }
            return Ok(None);
        }
        let target_ext = self.is_extensible_obj(cx.cell(target)?)?;
        let own = self.parse_complete_descriptor(&cx, res)?;
        let (ov, os) = (cx.root(own.value)?, cx.root(own.setter)?);
        let desc = own_as_descriptor(&cx, own.attrs, ov, os)?;
        let re_target = target_desc.map(|t| Own {
            attrs: t.attrs,
            value: cx.peek(target_val.unwrap()),
            setter: cx.peek(target_set.unwrap()),
        });
        if !self.is_compatible_descriptor(target_ext, re_target, &desc)? {
            return Err(self.error(ErrorKind::Type, &format!("'getOwnPropertyDescriptor' on proxy: trap returned descriptor for property '{k}' that is incompatible with the existing property in the proxy target")));
        }
        if !own.attrs.configurable() {
            match re_target {
                None => {
                    return Err(self.error(ErrorKind::Type, &format!("'getOwnPropertyDescriptor' on proxy: trap reported non-configurability for property '{k}' which is either non-existent or configurable in the proxy target")));
                }
                Some(t) if t.attrs.configurable() => {
                    return Err(self.error(ErrorKind::Type, &format!("'getOwnPropertyDescriptor' on proxy: trap reported non-configurability for property '{k}' which is either non-existent or configurable in the proxy target")));
                }
                Some(t) if !own.attrs.accessor() && !own.attrs.writable() && t.attrs.writable() => {
                    return Err(self.error(ErrorKind::Type, &format!("'getOwnPropertyDescriptor' on proxy: trap reported non-configurable and non-writable for property '{k}' which is non-configurable, writable in the proxy target")));
                }
                _ => {}
            }
        }
        Ok(Some(Own { attrs: own.attrs, value: cx.peek(ov), setter: cx.peek(os) }))
    }

    #[inline(never)]
    pub(crate) fn proxy_define_own(&self, proxy: &Cell<S::V>, key: Key, desc: &Descriptor<'_, S::V>) -> R<bool> {
        let _frame = self.origin.enter_aside();
        if matches!(key, Key::Private(_)) {
            return Ok(false);
        }
        if self.too_deep() {
            return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
        }
        let (raw_target, raw_handler) = self.proxy_parts(proxy.get(), "defineProperty")?;
        let cx = Scope::open(self);
        let (target, handler) = (cx.root(raw_target)?, cx.root(raw_handler)?);
        let Some(trap) = self.proxy_trap(&cx, handler, names::DEFINE_PROPERTY, "defineProperty")? else {
            return self.define_own(cx.cell(target)?, key, desc);
        };
        let key_val = cx.key_value(key)?;
        let desc_obj = to_descriptor_object(&cx, desc)?;
        let res = truthy(&self.store, cx.peek(cx.call(trap, handler, &[target, key_val, desc_obj])?));
        if !res {
            self.around.refusal.set(Some(Refusal::TrapFalsish { trap: "defineProperty", key: Some(key) }));
            return Ok(false);
        }
        self.check_not_absent(cx.peek(target), key)?;
        let k = self.proxy_key_text(key);
        let target_desc = self.own_property(cx.cell(target)?, key)?;
        let target_val = target_desc.map(|t| cx.root(t.value)).transpose()?;
        let target_set = target_desc.map(|t| cx.root(t.setter)).transpose()?;
        let target_ext = self.is_extensible_obj(cx.cell(target)?)?;
        let setting_non_config = desc.configurable == Some(false);
        let re_target = target_desc.map(|t| Own {
            attrs: t.attrs,
            value: cx.peek(target_val.unwrap()),
            setter: cx.peek(target_set.unwrap()),
        });
        match re_target {
            None => {
                if !target_ext {
                    return Err(self.error(ErrorKind::Type, &format!("'defineProperty' on proxy: trap returned truish for adding property '{k}'  to the non-extensible proxy target")));
                }
                if setting_non_config {
                    return Err(self.error(ErrorKind::Type, &format!("'defineProperty' on proxy: trap returned truish for defining non-configurable property '{k}' which is either non-existent or configurable in the proxy target")));
                }
            }
            Some(t) => {
                if !self.is_compatible_descriptor(target_ext, Some(t), desc)? {
                    return Err(self.error(ErrorKind::Type, &format!("'defineProperty' on proxy: trap returned truish for adding property '{k}'  that is incompatible with the existing property in the proxy target")));
                }
                if setting_non_config && t.attrs.configurable() {
                    return Err(self.error(ErrorKind::Type, &format!("'defineProperty' on proxy: trap returned truish for defining non-configurable property '{k}' which is either non-existent or configurable in the proxy target")));
                }
                if !t.attrs.accessor() && !t.attrs.configurable() && t.attrs.writable() && desc.writable == Some(false) {
                    return Err(self.error(ErrorKind::Type, &format!("'defineProperty' on proxy: trap returned truish for defining non-configurable property '{k}' which cannot be non-writable, unless there exists a corresponding non-configurable, non-writable own property of the target object.")));
                }
            }
        }
        Ok(true)
    }

    #[inline(never)]
    pub(crate) fn proxy_own_keys(&self, proxy: &Cell<S::V>) -> R<Vec<Key>> {
        if self.too_deep() {
            return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
        }
        let (raw_target, raw_handler) = self.proxy_parts(proxy.get(), "ownKeys")?;
        let cx = Scope::open(self);
        let (target, handler) = (cx.root(raw_target)?, cx.root(raw_handler)?);
        let Some(trap) = self.proxy_trap(&cx, handler, names::OWN_KEYS, "ownKeys")? else {
            if self.store.class(cx.peek(target)) == Class::Global && !self.allow_global_names() {
                return Err(Halt::Unsupported("the names of the global object"));
            }
            return self.own_keys(cx.cell(target)?);
        };
        let list = cx.call(trap, handler, &[target])?;
        if !cx.is_object(list) {
            return Err(self.error(ErrorKind::Type, "CreateListFromArrayLike called on non-object"));
        }
        let len_num = cx.to_number(cx.get(list, names::LENGTH)?)?;
        let len = if len_num.is_nan() || len_num <= 0.0 {
            0u64
        } else {
            len_num.trunc().min(9_007_199_254_740_991.0) as u64
        };
        if len > (1 << 27) {
            return Err(self.error(ErrorKind::Range, "Invalid array length"));
        }
        let mut keys = Vec::new();
        let mut seen = HashSet::new();
        for i in 0..len {
            let each = cx.child();
            each.charge(1)?;
            let idx = if i <= u32::MAX as u64 - 1 { Key::Index(i as u32) } else { each.key(&i.to_string())? };
            let entry = each.get(list, idx)?;
            let kind = each.kind(entry);
            if kind != Kind::String && kind != Kind::Symbol {
                let text = self.proxy_val_text(each.peek(entry));
                return Err(self.error(ErrorKind::Type, &format!("{text} is not a valid property name")));
            }
            let key = each.to_key(entry)?;
            if !seen.insert(key) {
                return Err(self.error(ErrorKind::Type, "'ownKeys' on proxy: trap returned duplicate entries"));
            }
            keys.push(key);
        }
        if self.store.class(cx.peek(target)) == Class::Global && !self.allow_global_names() {
            return Err(Halt::Unsupported("the names of the global object"));
        }
        let target_ext = self.is_extensible_obj(cx.cell(target)?)?;
        let target_keys = self.own_keys(cx.cell(target)?)?;
        let mut non_config = Vec::new();
        let mut config = Vec::new();
        for k in target_keys {
            cx.charge(1)?;
            match self.own_property(cx.cell(target)?, k)? {
                Some(p) if !p.attrs.configurable() => non_config.push(k),
                Some(_) => config.push(k),
                None => {}
            }
        }
        if target_ext && non_config.is_empty() {
            return Ok(keys);
        }
        let mut unchecked = seen;
        for k in non_config {
            if !unchecked.remove(&k) {
                let name = self.proxy_key_text(k);
                return Err(self.error(ErrorKind::Type, &format!("'ownKeys' on proxy: trap result did not include '{name}'")));
            }
        }
        if target_ext {
            return Ok(keys);
        }
        for k in config {
            if !unchecked.remove(&k) {
                let name = self.proxy_key_text(k);
                return Err(self.error(ErrorKind::Type, &format!("'ownKeys' on proxy: trap result did not include '{name}'")));
            }
        }
        if !unchecked.is_empty() {
            return Err(self.error(ErrorKind::Type, "'ownKeys' on proxy: trap returned extra keys but proxy target is non-extensible"));
        }
        Ok(keys)
    }

    /// `ValidateAndApplyPropertyDescriptor` compatibility check (without writing).
    pub(crate) fn is_compatible_descriptor(&self, extensible: bool, current: Option<Own<S::V>>, desc: &Descriptor<'_, S::V>) -> R<bool> {
        let Some(current) = current else {
            return Ok(extensible);
        };
        let was = current.attrs;
        if !was.configurable() {
            if desc.configurable == Some(true) || desc.enumerable.is_some_and(|e| e != was.enumerable()) {
                return Ok(false);
            }
            if desc.is_accessor() != was.accessor() && (desc.is_accessor() || desc.is_data()) {
                return Ok(false);
            }
            if was.accessor() {
                let differs = |given: Option<&Cell<S::V>>, has: S::V| given.is_some_and(|g| g.get().bits() != has.bits());
                if differs(desc.getter, current.value) || differs(desc.setter, current.setter) {
                    return Ok(false);
                }
            } else if !was.writable() {
                if desc.writable == Some(true) {
                    return Ok(false);
                }
                if let Some(v) = desc.value {
                    if !self.same_value(v.get(), current.value)? {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }

    /// `ToPropertyDescriptor` + `CompletePropertyDescriptor` for `getOwnPropertyDescriptor` trap output.
    fn parse_complete_descriptor(&self, cx: &Scope<'_, S>, obj: Local) -> R<Own<S::V>> {
        let has_field = |name: &str| -> R<Option<Local>> {
            let k = cx.key(name)?;
            if cx.has(obj, k)? { Ok(Some(cx.get(obj, k)?)) } else { Ok(None) }
        };
        let enumerable = has_field("enumerable")?.is_some_and(|v| cx.to_boolean(v));
        let configurable = has_field("configurable")?.is_some_and(|v| cx.to_boolean(v));
        let value = has_field("value")?;
        let writable = has_field("writable")?.map(|v| cx.to_boolean(v));
        let getter = has_field("get")?;
        if let Some(g) = getter {
            if !cx.is_undefined(g) && !cx.is_callable(g) {
                return Err(self.error(ErrorKind::Type, "Getter must be a function"));
            }
        }
        let setter = has_field("set")?;
        if let Some(s) = setter {
            if !cx.is_undefined(s) && !cx.is_callable(s) {
                return Err(self.error(ErrorKind::Type, "Setter must be a function"));
            }
        }
        let is_accessor = getter.is_some() || setter.is_some();
        let is_data = value.is_some() || writable.is_some();
        if is_accessor && is_data {
            return Err(self.error(ErrorKind::Type, "Invalid property descriptor. Cannot both specify accessors and a value or writable attribute"));
        }
        let mut attrs = Attrs::NONE;
        if enumerable {
            attrs = attrs.with(Attrs::ENUMERABLE);
        }
        if configurable {
            attrs = attrs.with(Attrs::CONFIGURABLE);
        }
        if is_accessor {
            attrs = attrs.with(Attrs::ACCESSOR);
            Ok(Own {
                attrs,
                value: getter.map_or(S::V::undefined(), |g| cx.peek(g)),
                setter: setter.map_or(S::V::undefined(), |s| cx.peek(s)),
            })
        } else {
            if writable == Some(true) {
                attrs = attrs.with(Attrs::WRITABLE);
            }
            Ok(Own {
                attrs,
                value: value.map_or(S::V::undefined(), |v| cx.peek(v)),
                setter: S::V::undefined(),
            })
        }
    }

    // ---- for-in (proxy-aware) ----

    /// The state of a `for-in` loop over `value`, or `undefined` when there is nothing to go through.
    #[inline(never)]
    pub(crate) fn for_in_start(&self, value: &Cell<S::V>) -> R<S::V> {
        if value.get().is_nullish() {
            return Ok(S::V::undefined());
        }
        let cx = Scope::open(self);
        let object = cx.root(self.to_object(value)?)?;
        if let Some(state) = self.plain_for_in(&cx, object)? {
            return Ok(state);
        }
        let holder = cx.root(cx.peek(object))?;
        let (mut out_keys, mut pairs, mut prev_keys): (Vec<Key>, Vec<(Key, bool)>, Vec<Vec<Key>>) = Default::default();
        let mut seen: Option<HashSet<Key>> = None;
        let (mut first, mut steps) = (true, 0usize);
        // A proxy further up the chain is the last object whose names are listed, as in V8.
        let to_the_end = self.store.class(cx.peek(object)) == Class::Proxy;
        loop {
            steps += 1;
            if steps > MAX_CHAIN {
                return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
            }
            let cur = cx.peek(holder);
            let is_proxy = self.store.class(cur) == Class::Proxy;
            pairs.clear();
            if !is_proxy && self.store.own_for_in_keys(cur, &mut pairs) {
                let next_proto = cx.root(self.proto_of(cur)?)?;
                let last = !cx.is_object(next_proto);
                if !pairs.is_empty() {
                    self.charge(pairs.len() as u32)?;
                }
                for &(key, enumerable) in &pairs {
                    if enumerable && (first || !materialize_seen(&mut seen, &mut prev_keys).contains(&key)) {
                        out_keys.push(key);
                    }
                }
                if last {
                    break;
                }
                if let Some(set) = seen.as_mut() {
                    set.extend(pairs.iter().map(|&(k, _)| k));
                } else {
                    prev_keys.push(pairs.iter().map(|&(k, _)| k).collect());
                }
                cx.assign(holder, next_proto);
                first = false;
                continue;
            }
            let keys = self.own_keys(cx.cell(holder)?)?;
            let next_proto = cx.root(self.proto_of(cx.peek(holder))?)?;
            let last = !cx.is_object(next_proto) || (is_proxy && !to_the_end);
            for key in keys {
                if matches!(key, Key::Symbol(_)) {
                    continue;
                }
                self.charge(1)?;
                if !first && materialize_seen(&mut seen, &mut prev_keys).contains(&key) {
                    continue;
                }
                if is_proxy {
                    if !last {
                        materialize_seen(&mut seen, &mut prev_keys).insert(key);
                    }
                    out_keys.push(key);
                    continue;
                }
                let Some(own) = self.own_property(cx.cell(holder)?, key)? else { continue };
                if !last {
                    materialize_seen(&mut seen, &mut prev_keys).insert(key);
                }
                if own.attrs.enumerable() {
                    out_keys.push(key);
                }
            }
            if last {
                break;
            }
            cx.assign(holder, next_proto);
            first = false;
        }
        if out_keys.is_empty() {
            return Ok(S::V::undefined());
        }
        let list = cx.array()?;
        let (list_cell, val_cell) = (cx.cell(list)?, cx.cell(cx.undefined())?);
        for (n, key) in out_keys.into_iter().enumerate() {
            let kv = match key {
                Key::Name(atom) => self.store.atom(atom),
                _ => {
                    let each = cx.child();
                    each.peek(each.key_value(key)?)
                }
            };
            val_cell.set(kv);
            if !self.store.put_element(list_cell, n as u32, val_cell).map_err(Failure::halt)? {
                let each = cx.child();
                let rooted = each.root(val_cell.get())?;
                each.define(list, Key::Index(n as u32), rooted, Attrs::DATA)?;
            }
        }
        self.for_in_state(&cx, object, list, None)
    }

    /// The next key of a `for-in` loop, or `None` at the end.
    #[inline(never)]
    pub(crate) fn for_in_next(&self, state: &Cell<S::V>) -> R<Option<S::V>> {
        if !state.get().is_object() {
            return Ok(None);
        }
        if let Some(name) = self.plain_for_in_next(state.get())? {
            return Ok(Some(name));
        }
        loop {
            let list = self.store.slot(state.get(), 1);
            let done = self.store.slot(state.get(), 2).as_int32().unwrap_or(0) as u32;
            if done >= self.store.length(list) {
                return Ok(None);
            }
            self.store.set_slot(state.get(), 2, S::V::int32(done as i32 + 1));
            let cx = Scope::open(self);
            cx.charge(1)?;
            let name = self
                .store
                .ic_get_elem(list, done)
                .or_else(|| self.store.own(list, Key::Index(done)).map(|p| p.value));
            let Some(name) = name else { continue };
            let name = cx.root(name)?;
            let key = cx.to_key(name)?;
            if self.for_in_has(&cx, cx.root(self.store.slot(state.get(), 0))?, key)? {
                return Ok(Some(cx.peek(name)));
            }
        }
    }

    /// Whether a name that was listed still counts: one that an object of the chain has, enumerable or not, unless a
    /// proxy comes first. That is asked for the property, and says no with one that is not enumerable.
    fn for_in_has(&self, cx: &Scope<'_, S>, object: Local, key: Key) -> R<bool> {
        let holder = cx.root(cx.peek(object))?;
        for _ in 0..=MAX_CHAIN {
            let each = cx.child();
            let next = match self.has_before_proxy(each.peek(holder), key)? {
                Found::Yes => return Ok(true),
                Found::No => return Ok(false),
                Found::Proxy(proxy) => {
                    each.assign(holder, each.root(proxy)?);
                    if let Some(own) = self.own_property(each.cell(holder)?, key)? {
                        return Ok(own.attrs.enumerable());
                    }
                    each.root(self.proto_of(each.peek(holder))?)?
                }
            };
            if !each.is_object(next) {
                return Ok(false);
            }
            each.assign(holder, next);
        }
        Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"))
    }
}

fn materialize_seen<'a>(seen: &'a mut Option<HashSet<Key>>, prev: &mut Vec<Vec<Key>>) -> &'a mut HashSet<Key> {
    seen.get_or_insert_with(|| {
        let mut set = HashSet::with_capacity(prev.iter().map(Vec::len).sum());
        for keys in prev.drain(..) {
            set.extend(keys);
        }
        set
    })
}

fn own_as_descriptor<'a, S: Store>(cx: &'a Scope<'_, S>, attrs: Attrs, value: Local<'a>, setter: Local<'a>) -> R<Descriptor<'a, S::V>> {
    if attrs.accessor() {
        Ok(Descriptor {
            value: None,
            getter: Some(cx.cell(value)?),
            setter: Some(cx.cell(setter)?),
            writable: None,
            enumerable: Some(attrs.enumerable()),
            configurable: Some(attrs.configurable()),
        })
    } else {
        Ok(Descriptor {
            value: Some(cx.cell(value)?),
            getter: None,
            setter: None,
            writable: Some(attrs.writable()),
            enumerable: Some(attrs.enumerable()),
            configurable: Some(attrs.configurable()),
        })
    }
}

fn to_descriptor_object<'s, S: Store>(cx: &'s Scope<'_, S>, desc: &Descriptor<'_, S::V>) -> R<Local<'s>> {
    let obj = cx.object()?;
    if let Some(v) = desc.value {
        let v = cx.root(v.get())?;
        cx.define(obj, names::VALUE, v, Attrs::DATA)?;
    }
    if let Some(w) = desc.writable {
        cx.define(obj, cx.key("writable")?, cx.boolean(w), Attrs::DATA)?;
    }
    if let Some(g) = desc.getter {
        let g = cx.root(g.get())?;
        cx.define(obj, cx.key("get")?, g, Attrs::DATA)?;
    }
    if let Some(s) = desc.setter {
        let s = cx.root(s.get())?;
        cx.define(obj, cx.key("set")?, s, Attrs::DATA)?;
    }
    if let Some(e) = desc.enumerable {
        cx.define(obj, cx.key("enumerable")?, cx.boolean(e), Attrs::DATA)?;
    }
    if let Some(c) = desc.configurable {
        cx.define(obj, cx.key("configurable")?, cx.boolean(c), Attrs::DATA)?;
    }
    Ok(obj)
}

/// Native entry point for callable and constructible proxies (`[[Call]]` and `[[Construct]]`).
fn proxy_call<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> R<Local<'s>> {
    let vm = cx.vm();
    let construct = args.new_target().is_some();
    let trap_name = if construct { "construct" } else { "apply" };
    let (raw_target, raw_handler) = vm.proxy_parts(cx.peek(args.callee()), trap_name)?;
    let (target, handler) = (cx.root(raw_target)?, cx.root(raw_handler)?);
    let passed: Vec<Local> = args.iter().collect();
    if construct {
        let new_target = args.new_target().expect("checked");
        let Some(trap) = vm.proxy_trap(cx, handler, names::CONSTRUCT, "construct")? else {
            return cx.construct_as(target, new_target, &passed);
        };
        let list = cx.array()?;
        for (i, &arg) in passed.iter().enumerate() {
            cx.define(list, Key::Index(i as u32), arg, Attrs::DATA)?;
        }
        let res = cx.call(trap, handler, &[target, list, new_target])?;
        if !cx.is_object(res) {
            let val = vm.proxy_val_text(cx.peek(res));
            return Err(vm.error(ErrorKind::Type, &format!("'construct' on proxy: trap returned non-object ('{val}')")));
        }
        Ok(res)
    } else {
        let Some(trap) = vm.proxy_trap(cx, handler, names::APPLY, "apply")? else {
            return cx.call(target, args.this(), &passed);
        };
        let list = cx.array()?;
        for (i, &arg) in passed.iter().enumerate() {
            cx.define(list, Key::Index(i as u32), arg, Attrs::DATA)?;
        }
        cx.call(trap, handler, &[target, args.this(), list])
    }
}

impl<S: Store> Scope<'_, S> {
    /// `IsArray`.
    pub fn is_array(&self, value: Local) -> R<bool> {
        self.vm().is_array_val(self.peek(value))
    }

    /// `IsArray` naming `op` if a revoked proxy is encountered (e.g. `"Object.prototype.toString"`).
    pub fn is_array_for(&self, value: Local, op: &str) -> R<bool> {
        self.vm().is_array_for(self.peek(value), op)
    }

    /// Creates a `Proxy` exotic object wrapping `target` with `handler`.
    pub fn new_proxy(&self, target: Local, handler: Local) -> R<Local<'_>> {
        self.vm().new_proxy(self, target, handler)
    }

    /// Revokes a `Class::Proxy` object.
    pub fn revoke_proxy(&self, proxy: Local) {
        self.vm().revoke_proxy(self.peek(proxy));
    }
}
