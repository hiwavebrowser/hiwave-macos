//! Namespace objects: what `import * as ns` gives.
//!
//! The object has a property for each export, in the order of their names, and `Symbol.toStringTag`. A property does not
//! hold the value. It says where the value is, as an accessor whose getter is a function that stands for the exporting
//! module's environment and whose setter is the number of the slot there; or, for an export that is a namespace itself,
//! that object and `undefined`. Everything that reads stored properties without asking [`Vm::namespace_own`] sees an
//! accessor, so none of it can take the place for the value.
use super::*;
use crate::runtime::Descriptor;
use crate::store::Own;
use std::collections::HashMap;

impl<S: Store> Vm<S> {
    /// The namespace object of a linked module, which is the same one every time. It is made when it is first asked for,
    /// together with those it leads to.
    pub(crate) fn namespace(&self, root: ModuleId) -> Result<S::V, Halt> {
        let Ok(_realm_guard) = self.enter_realm_of(root) else {
            return Err(self.unworded(ErrorKind::Type, "the module's document was removed"));
        };
        let made = self.kept(root, Kept::Namespace)?;
        if made.is_object() {
            return Ok(made);
        }
        let cx = Scope::open(self);
        // The objects first, since modules can lead to each other. They are kept with their modules only when all are
        // finished: this can stop halfway.
        let (new, mut found, mut at) = (cx.array()?, Vec::new(), HashMap::new());
        let mut open = vec![root];
        while let Some(module) = open.pop() {
            if at.contains_key(&module) || self.kept(module, Kept::Namespace)?.is_object() {
                continue;
            }
            let exports = self.modules.borrow_mut().graph.exports(module);
            open.extend(exports.iter().filter_map(|(_, binding)| if let Binding::Namespace(other) = binding { Some(*other) } else { None }));
            let each = cx.child();
            each.define(new, Key::Index(found.len() as u32), each.object_with(each.null(), Class::Namespace, 0)?, Attrs::DATA)?;
            at.insert(module, found.len() as u32);
            found.push((module, exports));
        }
        let object = |module: ModuleId| match at.get(&module) {
            Some(i) => self.store.own(cx.peek(new), Key::Index(*i)).map(|own| own.value).ok_or(Halt::Unsupported("a namespace that was not kept")),
            None => self.kept(module, Kept::Namespace),
        };
        for (module, exports) in &found {
            for (name, binding) in exports {
                let each = cx.child();
                each.charge(1)?;
                let key = Key::of_units(name, |units| self.store.intern(units)).map_err(OutOfMemory::halt)?;
                let (place, slot) = match *binding {
                    Binding::Slot { module, slot, .. } => (self.kept(module, Kept::Code)?, S::V::int32(i32::from(slot))),
                    Binding::Namespace(other) => (object(other)?, S::V::undefined()),
                    Binding::Missing => continue,
                };
                let (place, slot) = (each.root(place)?, each.root(slot)?);
                each.define_accessor(each.root(object(*module)?)?, key, place, slot, Attrs::ENUMERABLE)?;
            }
            let each = cx.child();
            let object = each.root(object(*module)?)?;
            each.define(object, Key::TO_STRING_TAG, each.string("Module")?, Attrs::NONE)?;
            let _ = each.prevent_extensions(object)?;
        }
        // Nothing from here on can fail.
        let all = self.store.registers()[intrinsic::MODULES].get();
        for (module, i) in &at {
            if let Some(own) = self.store.own(cx.peek(new), Key::Index(*i)) {
                self.store.put(all, Kept::Namespace.of(*module), own.value);
            }
        }
        self.kept(root, Kept::Namespace)
    }

    /// The value behind a stored property of a namespace object; the hole while its declaration has not run.
    fn behind(&self, own: &Own<S::V>) -> S::V {
        match own.setter.as_int32() {
            Some(slot) if own.attrs.accessor() => self.store.env_get(own.value, 0, slot as u16),
            _ => own.value,
        }
    }

    /// `[[GetOwnProperty]]` of a namespace object.
    pub(crate) fn namespace_own(&self, object: S::V, key: Key) -> Result<Option<Own<S::V>>, Halt> {
        let Some(own) = self.store.own(object, key) else { return Ok(None) };
        if !own.attrs.accessor() {
            return Ok(Some(own));
        }
        let value = self.behind(&own);
        if value.kind() == Kind::Hole {
            // Chrome has two texts for this, by what asks.
            return Err(self.unworded(ErrorKind::Reference, "an export before its declaration"));
        }
        Ok(Some(Own { attrs: Attrs::ENUMERABLE.with(Attrs::WRITABLE), value, setter: S::V::undefined() }))
    }

    /// `[[Get]]` of a namespace object, which has no prototype.
    pub(crate) fn namespace_get(&self, object: S::V, key: Key) -> Result<S::V, Halt> {
        let Some(own) = self.store.own(object, key) else { return Ok(S::V::undefined()) };
        let value = self.behind(&own);
        if value.kind() != Kind::Hole {
            return Ok(value);
        }
        Err(match key {
            Key::Name(atom) => self.unset_member(&self.store.with_string(self.store.atom(atom), String::from_utf16_lossy)),
            Key::Index(i) => self.unset_member(&i.to_string()),
            _ => self.unworded(ErrorKind::Reference, "an export before its declaration"),
        })
    }

    #[cold]
    pub(super) fn unset_member(&self, name: &str) -> Halt {
        self.error(ErrorKind::Reference, &format!("Failed to read the '{name}' property from 'Module': Cannot access '{name}' before initialization"))
    }

    /// `[[DefineOwnProperty]]` for a name: it changes nothing, and accepts a description of what is there.
    pub(crate) fn namespace_define(&self, object: S::V, key: Key, desc: &Descriptor<'_, S::V>) -> Result<bool, Halt> {
        let Some(own) = self.namespace_own(object, key)? else { return Ok(false) };
        if desc.is_accessor() || desc.configurable == Some(true) || desc.enumerable == Some(false) || desc.writable == Some(false) {
            return Ok(false);
        }
        desc.value.map_or(Ok(true), |value| self.same_value(value.get(), own.value))
    }

    /// Whether `object` has a property `key` that is there for good, whatever its value is: a string wrapper's character
    /// or an export. Asking does not read the export, so it need not have a value yet.
    pub(crate) fn is_fixed(&self, object: S::V, key: Key) -> bool {
        self.is_string_index(object, key) || (self.store.class(object) == Class::Namespace && self.store.own(object, key).is_some())
    }
}
