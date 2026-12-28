//! Refusal reasons and Chrome 148 error formatting for Proxy traps and invariant checks.
use crate::convert::number_to_string;
use crate::interp::{Halt, Vm};
use crate::registers::intrinsic;
use crate::store::{Class, ErrorKind, Key, Kind, Store, Word};

/// Why a fallible object operation returned `false`, so callers throw Chrome's text without extra traps (Rule 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A proxy trap returned a falsy value.
    TrapFalsish { trap: &'static str, key: Option<Key> },
    /// `[[DefineOwnProperty]]` failed because an existing property could not be redefined.
    CannotRedefine(Key),
    /// `[[DefineOwnProperty]]` failed because the object is not extensible.
    CannotDefine(Key),
    /// `[[DefineOwnProperty]]` failed on a typed array index.
    InvalidTypedIndex,
    /// `[[SetPrototypeOf]]` failed on `Object.prototype`.
    ImmutablePrototype,
    /// `[[SetPrototypeOf]]` failed because of a prototype cycle.
    CyclicPrototype,
    /// `[[SetPrototypeOf]]` failed because the object is not extensible.
    NotExtensible,
}

impl<S: Store> Vm<S> {
    /// Unwraps nested proxies via slot 0 without running any traps (Rule 1). Returns `null` on revoked or cyclic chains.
    pub(crate) fn unwrap_proxy_target(&self, mut value: S::V) -> S::V {
        let mut steps = 0usize;
        while value.is_object() && self.store.class(value) == Class::Proxy {
            steps += 1;
            if steps > super::MAX_CHAIN {
                return S::V::null();
            }
            let handler = self.store.slot(value, super::HANDLER);
            if handler.is_nullish() {
                return S::V::null();
            }
            value = self.store.slot(value, super::TARGET);
        }
        value
    }

    /// Whether `object` has an own `NOT_BUILT` built-in marker at `key` (no traps).
    pub(crate) fn is_absent_stored(&self, object: S::V, key: Key) -> bool {
        if !object.is_object() || self.store.class(object) == Class::Proxy {
            return false;
        }
        let not_built = self.store.registers()[intrinsic::NOT_BUILT].get().bits();
        matches!(self.store.own(object, key), Some(own) if own.attrs.accessor() && own.value.bits() == not_built)
    }

    /// Stops if `object` holds a `NOT_BUILT` marker at `key` (Rule 2).
    pub(crate) fn check_not_absent(&self, object: S::V, key: Key) -> Result<(), Halt> {
        if self.is_absent_stored(object, key) {
            return Err(Halt::Unsupported("redefining a built-in that is not there yet"));
        }
        Ok(())
    }

    /// Records why a non-proxy `[[DefineOwnProperty]]` returned `false` (Rule 3). Returns `false`.
    pub(crate) fn record_define_refusal(&self, object: S::V, key: Key) -> bool {
        let class = self.store.class(object);
        let refusal = if self.is_element_key(class, key) {
            if self.has_element_at(object, key) {
                Refusal::CannotRedefine(key)
            } else {
                Refusal::InvalidTypedIndex
            }
        } else if self.is_string_index(object, key)
            || (class == Class::String && key == crate::names::LENGTH)
            || (class == Class::Array && key == crate::names::LENGTH)
            || self.store.own(object, key).is_some()
        {
            Refusal::CannotRedefine(key)
        } else {
            Refusal::CannotDefine(key)
        };
        self.around.refusal.set(Some(refusal));
        false
    }

    /// Throws the strict-mode refusal error for `assign` or `delete_from` (Rule 3).
    #[cold]
    #[inline(never)]
    pub(crate) fn strict_refusal(&self, fallback: &str) -> Halt {
        if let Some(Refusal::TrapFalsish { trap, key }) = self.around.refusal.take() {
            return self.proxy_trap_falsish(trap, key);
        }
        self.unworded(ErrorKind::Type, fallback)
    }

    /// Formats a property key as V8 shows it inside error messages.
    pub(crate) fn proxy_key_text(&self, key: Key) -> String {
        match key {
            Key::Index(i) => i.to_string(),
            Key::Name(atom) => self.store.with_string(self.store.atom(atom), String::from_utf16_lossy),
            Key::Symbol(_) => {
                let sym = self.store.key_symbol(key);
                let desc = self.store.symbol_description(sym);
                if desc.is_undefined() {
                    "Symbol()".to_owned()
                } else {
                    let text = self.store.with_string(desc, String::from_utf16_lossy);
                    format!("Symbol({text})")
                }
            }
            Key::Private(_) => String::new(),
        }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn nullish_key_error(&self, verb: &str, gerund: &str, base: S::V, key: Key) -> Halt {
        let who = if base.kind() == Kind::Null { "null" } else { "undefined" };
        let name = self.proxy_key_text(key);
        let msg = if name.is_empty() {
            format!("Cannot {verb} properties of {who}")
        } else {
            format!("Cannot {verb} properties of {who} ({gerund} '{name}')")
        };
        self.unworded(ErrorKind::Type, &msg)
    }

    /// Formats a nullish element-access error without invoking user `toString`/`valueOf` on `key`.
    #[cold]
    #[inline(never)]
    pub(crate) fn nullish_val_error(&self, verb: &str, gerund: &str, base: S::V, key: S::V) -> Halt {
        let who = if base.kind() == Kind::Null { "null" } else { "undefined" };
        let label = match key.kind() {
            Kind::String => Some(self.store.with_string(key, String::from_utf16_lossy)),
            Kind::Int32 => Some(key.as_int32().unwrap_or(0).to_string()),
            Kind::Double => Some(number_to_string(key.as_f64().unwrap_or(f64::NAN))),
            Kind::Bool => Some(if key.as_bool().unwrap_or(false) { "true" } else { "false" }.to_owned()),
            Kind::Null => Some("null".to_owned()),
            Kind::Undefined => Some("undefined".to_owned()),
            Kind::Symbol => {
                let desc = self.store.symbol_description(key);
                Some(if desc.is_undefined() {
                    "Symbol()".to_owned()
                } else {
                    format!("Symbol({})", self.store.with_string(desc, String::from_utf16_lossy))
                })
            }
            Kind::BigInt | Kind::Object | Kind::Hole => None,
        };
        let msg = match label {
            Some(name) => format!("Cannot {verb} properties of {who} ({gerund} '{name}')"),
            None => format!("Cannot {verb} properties of {who}"),
        };
        self.unworded(ErrorKind::Type, &msg)
    }

    /// Formats a value briefly without running user code, matching V8's proxy error messages.
    pub(super) fn proxy_val_text(&self, value: S::V) -> String {
        let v = self.unwrap_proxy_target(value);
        match v.kind() {
            Kind::Undefined => "undefined".to_owned(),
            Kind::Null => "null".to_owned(),
            Kind::Bool => if v.as_bool().unwrap_or(false) { "true" } else { "false" }.to_owned(),
            Kind::Int32 => v.as_int32().unwrap_or(0).to_string(),
            Kind::Double => number_to_string(v.as_f64().unwrap_or(f64::NAN)),
            Kind::String => self.store.with_string(v, String::from_utf16_lossy),
            Kind::BigInt => {
                let mut text = self.with_bigint(v, |x, meter| sg_bigint::to_string(x, 10, meter)).unwrap_or_default();
                text.push('n');
                text
            }
            Kind::Symbol => {
                let desc = self.store.symbol_description(v);
                if desc.is_undefined() {
                    "Symbol()".to_owned()
                } else {
                    format!("Symbol({})", self.store.with_string(desc, String::from_utf16_lossy))
                }
            }
            Kind::Object => match self.store.class(v) {
                Class::Array => "[object Array]".to_owned(),
                Class::Function => "#<Function>".to_owned(),
                _ => "#<Object>".to_owned(),
            },
            Kind::Hole => String::new(),
        }
    }

    /// Exact Chrome 148 text for a trap that returned falsish.
    #[cold]
    #[inline(never)]
    pub(crate) fn proxy_trap_falsish(&self, trap: &str, key: Option<Key>) -> Halt {
        let msg = match (trap, key) {
            ("preventExtensions", _) => "'preventExtensions' on proxy: trap returned falsish".to_owned(),
            ("setPrototypeOf", _) => "'setPrototypeOf' on proxy: trap returned falsish for property 'undefined'".to_owned(),
            (trap, Some(k)) => format!("'{trap}' on proxy: trap returned falsish for property '{}'", self.proxy_key_text(k)),
            (trap, None) => format!("'{trap}' on proxy: trap returned falsish"),
        };
        self.error(ErrorKind::Type, &msg)
    }

    /// Exact Chrome 148 text when a trap property is neither nullish nor callable.
    #[cold]
    #[inline(never)]
    pub(super) fn proxy_trap_not_callable(&self, trap: &str, value: S::V, handler: S::V) -> Halt {
        if trap == "apply" || trap == "construct" {
            // Chrome names the call expression (e.g. `p is not a function`), which the VM does not keep.
            return self.unworded(ErrorKind::Type, "not a function");
        }
        let val = self.proxy_val_text(value);
        let obj = self.proxy_val_text(handler);
        self.error(ErrorKind::Type, &format!("'{val}' returned for property '{trap}' of object '{obj}' is not a function"))
    }
}
