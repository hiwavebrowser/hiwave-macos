//! What an ordinary object does when it is asked, with the attributes checked: `Object.defineProperty`, an
//! assignment, `delete`, and the order of its keys. Nothing here calls a function: a getter or a setter is handed
//! back for the caller to call.

use crate::{Attributes, Objects, PropertyKey};
use sg_heap::{Local, OutOfMemory, Scope, OBJECT};
use sg_value::Value;

/// The heap kind of an accessor's pair: the getter, then the setter, each a function or `undefined`. Script never
/// sees one.
pub const KIND_PAIR: u16 = OBJECT | 2;

/// What `Object.defineProperty` is given: any of the six fields, but not a value or `writable` together with a
/// getter or a setter.
#[derive(Clone, Copy, Default)]
pub struct Descriptor<'s> {
    pub value: Option<Local<'s>>,
    pub get: Option<Local<'s>>,
    pub set: Option<Local<'s>>,
    pub writable: Option<bool>,
    pub enumerable: Option<bool>,
    pub configurable: Option<bool>,
}

/// An own property as script can see it.
#[derive(Clone, Copy)]
pub enum OwnProperty<'s> {
    Data { value: Local<'s>, attributes: Attributes },
    /// `get` and `set` are functions or `undefined`.
    Accessor { get: Local<'s>, set: Local<'s>, attributes: Attributes },
}

/// What an assignment came to.
#[derive(Clone, Copy)]
pub enum Stored<'s> {
    Done,
    /// A read-only property, an accessor without a setter, or a new key on an object that takes none.
    Refused,
    /// The caller calls this setter with the object and the value.
    Setter(Local<'s>),
}

impl Objects {
    /// A new pair for an accessor property.
    pub fn pair<'s>(&self, scope: &'s Scope<Value>, get: Local, set: Local) -> Result<Local<'s>, OutOfMemory> {
        let _ = (scope, get, set);
        todo!("SG2 slice 6")
    }

    /// The getter of a pair: a function or `undefined`.
    pub fn getter<'s>(&self, scope: &'s Scope<Value>, pair: Local) -> Local<'s> {
        let _ = (scope, pair);
        todo!("SG2 slice 6")
    }

    pub fn setter<'s>(&self, scope: &'s Scope<Value>, pair: Local) -> Local<'s> {
        let _ = (scope, pair);
        todo!("SG2 slice 6")
    }

    /// The object's own property under a name, a symbol or an array index.
    pub fn get_own_property<'s>(
        &self,
        scope: &'s Scope<Value>,
        object: Local,
        key: PropertyKey,
    ) -> Option<OwnProperty<'s>> {
        let _ = (scope, object, key);
        todo!("SG2 slice 6")
    }

    /// `Object.defineProperty` on an ordinary object. `false` is a refusal, and the object is as it was.
    /// `same_string` is asked whether two different strings, or two different bigints, are the same value; it is
    /// not asked anything else. Panics for a descriptor that is both data and accessor.
    pub fn define_property(
        &self,
        scope: &Scope<Value>,
        object: Local,
        key: PropertyKey,
        descriptor: Descriptor,
        same_string: impl FnOnce(Local, Local) -> bool,
    ) -> Result<bool, OutOfMemory> {
        let _ = (scope, object, key, descriptor, same_string);
        todo!("SG2 slice 6")
    }

    /// `delete object[key]`: `false`, and nothing changes, for a property that is not configurable.
    pub fn delete(&self, scope: &Scope<Value>, object: Local, key: PropertyKey) -> bool {
        let _ = (scope, object, key);
        todo!("SG2 slice 6")
    }

    /// Every own key in the order script sees: array indices going up, then names, then symbols, each of the
    /// last two in the order they were added.
    pub fn own_property_keys(&self, scope: &Scope<Value>, object: Local) -> Vec<PropertyKey> {
        let _ = (scope, object);
        todo!("SG2 slice 6")
    }

    /// `object[key] = value` with the object itself as the receiver: the object's own property, or the nearest
    /// prototype's, decides. Calls no setter.
    pub fn set<'s>(
        &self,
        scope: &'s Scope<Value>,
        object: Local,
        key: PropertyKey,
        value: Local,
    ) -> Result<Stored<'s>, OutOfMemory> {
        let _ = (scope, object, key, value);
        todo!("SG2 slice 6")
    }

    /// Whether any object that is a prototype has ever had an element. While this is `false`, a store to an index
    /// the object does not have cannot meet a setter or a read-only element above it.
    pub fn any_prototype_has_elements(&self) -> bool {
        todo!("SG2 slice 6")
    }
}
