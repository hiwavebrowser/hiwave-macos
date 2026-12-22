//! What an ordinary object does when it is asked, with the attributes checked: `Object.defineProperty`, an
//! assignment, `delete`, and the order of its keys. Nothing here calls a function: a getter or a setter is handed
//! back for the caller to call.

use crate::array::as_length;
use crate::{Attributes, DefineError, Objects, PropertyKey};
use sg_heap::{Local, OutOfMemory, Scope, OBJECT};
use sg_value::{Kind, Value};

/// The heap kind of an accessor's pair: the getter, then the setter, each a function or `undefined`. Script never
/// sees one.
pub const KIND_PAIR: u16 = OBJECT | 2;
const GET: u32 = 0;
const SET: u32 = 1;

const WRITABLE: Attributes = Attributes::WRITABLE;
const ENUMERABLE: Attributes = Attributes::ENUMERABLE;
const CONFIGURABLE: Attributes = Attributes::CONFIGURABLE;
const ACCESSOR: Attributes = Attributes::ACCESSOR;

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
    /// The key is an array's length and the value is not a whole number from 0 to 2^32 - 1. Nothing has changed:
    /// the caller converts the value, which can run script or throw, and calls `Objects::set_array_length`.
    Length,
}

/// The flags that are on, as attributes.
fn flags(writable: bool, enumerable: bool, configurable: bool, accessor: bool) -> Attributes {
    [(writable, WRITABLE), (enumerable, ENUMERABLE), (configurable, CONFIGURABLE), (accessor, ACCESSOR)]
        .into_iter()
        .filter(|(on, _)| *on)
        .fold(Attributes::from_bits(0), |all, (_, flag)| all.with(flag))
}

/// What `set` does next, decided while looking at one object of the chain.
enum Step {
    Up,
    /// The object's own writable property, with these attributes.
    Write(Attributes),
    /// A writable property of a prototype, or nothing anywhere: the object gets its own.
    Create,
    Refuse,
    Call,
}

impl Objects {
    /// A new pair for an accessor property.
    pub fn pair<'s>(&self, scope: &'s Scope<Value>, get: Local, set: Local) -> Result<Local<'s>, OutOfMemory> {
        let pair = scope.alloc(KIND_PAIR, 2)?;
        scope.store(pair, GET, get);
        scope.store(pair, SET, set);
        Ok(pair)
    }

    /// The getter of a pair: a function or `undefined`.
    pub fn getter<'s>(&self, scope: &'s Scope<Value>, pair: Local) -> Local<'s> {
        assert_eq!(scope.kind(pair), KIND_PAIR, "not an accessor's pair");
        scope.load(pair, GET)
    }

    pub fn setter<'s>(&self, scope: &'s Scope<Value>, pair: Local) -> Local<'s> {
        assert_eq!(scope.kind(pair), KIND_PAIR, "not an accessor's pair");
        scope.load(pair, SET)
    }

    /// What the object stores under the key, a value or a pair, and its attributes.
    fn held<'s>(&self, scope: &'s Scope<Value>, object: Local, key: PropertyKey) -> Option<(Local<'s>, Attributes)> {
        match key.as_index() {
            Some(index) => self.get_own_index(scope, object, index),
            None => self.get_own(scope, object, key),
        }
    }

    /// Stores a value or a pair under the key with these attributes, asking nothing.
    fn hold(
        &self,
        scope: &Scope<Value>,
        object: Local,
        key: PropertyKey,
        attributes: Attributes,
        held: Local,
    ) -> Result<(), DefineError> {
        match key.as_index() {
            Some(index) => self.define_index(scope, object, index, attributes, held),
            None => self.define_own(scope, object, key, attributes, held).map(drop),
        }
    }

    /// The object's own property under a name, a symbol or an array index.
    pub fn get_own_property<'s>(
        &self,
        scope: &'s Scope<Value>,
        object: Local,
        key: PropertyKey,
    ) -> Option<OwnProperty<'s>> {
        let (held, attributes) = self.held(scope, object, key)?;
        Some(match attributes.contains(ACCESSOR) {
            true => OwnProperty::Accessor { get: scope.load(held, GET), set: scope.load(held, SET), attributes },
            false => OwnProperty::Data { value: held, attributes },
        })
    }

    /// `Object.defineProperty` on an ordinary object or an array. `false` is a refusal, and the object is as it
    /// was; except that an array's length that was to be made less stops just past an element that cannot be
    /// deleted, and is then also read-only if the descriptor said so. `same_string` is asked whether two
    /// different strings, or two different bigints, are the same value; it is not asked anything else. Panics
    /// for a descriptor that is both data and accessor, and for a value of an array's length that is not a whole
    /// number from 0 to 2^32 - 1: the caller converts it, which can run script or throw.
    pub fn define_property(
        &self,
        scope: &Scope<Value>,
        object: Local,
        key: PropertyKey,
        descriptor: Descriptor,
        same_string: impl FnOnce(Local, Local) -> bool,
    ) -> Result<bool, OutOfMemory> {
        match self.is_array_length(scope, object, key) {
            true => self.define_length(scope, object, key, descriptor),
            false => self.define_ordinary(scope, object, key, descriptor, same_string),
        }
    }

    /// The specification's ValidateAndApplyPropertyDescriptor.
    pub(crate) fn define_ordinary(
        &self,
        scope: &Scope<Value>,
        object: Local,
        key: PropertyKey,
        descriptor: Descriptor,
        same_string: impl FnOnce(Local, Local) -> bool,
    ) -> Result<bool, OutOfMemory> {
        let d = descriptor;
        let (is_accessor, is_data) = (d.get.is_some() || d.set.is_some(), d.value.is_some() || d.writable.is_some());
        assert!(!(is_accessor && is_data), "a descriptor cannot be both data and accessor");
        let inner = scope.child();
        let undefined = inner.immediate(Value::undefined());
        let done = |held: Result<(), DefineError>| match held {
            Ok(()) => Ok(true),
            Err(DefineError::NotExtensible) => Ok(false),
            Err(DefineError::OutOfMemory) => Err(OutOfMemory),
        };
        let Some((held, current)) = self.held(&inner, object, key) else {
            // A new property: what the descriptor leaves out is `false` or `undefined`.
            if !self.is_extensible(&inner, object) {
                return Ok(false);
            }
            let is = |flag: Option<bool>| flag.unwrap_or(false);
            let attributes = flags(is(d.writable), is(d.enumerable), is(d.configurable), is_accessor);
            let held = match is_accessor {
                true => self.pair(&inner, d.get.unwrap_or(undefined), d.set.unwrap_or(undefined))?,
                false => d.value.unwrap_or(undefined),
            };
            return done(self.hold(&inner, object, key, attributes, held));
        };
        let was = |flag: Attributes| current.contains(flag);
        if !was(CONFIGURABLE) {
            // Nothing that script could tell apart may change, but a writable property may stop being one.
            let shown = d.enumerable.is_some_and(|enumerable| enumerable != was(ENUMERABLE));
            if d.configurable == Some(true) || shown || (is_accessor && !was(ACCESSOR)) || (is_data && was(ACCESSOR)) {
                return Ok(false);
            }
            if was(ACCESSOR) {
                let differs = |given: Option<Local>, slot| {
                    given.is_some_and(|given| !inner.is_same(given, inner.load(held, slot)))
                };
                if differs(d.get, GET) || differs(d.set, SET) {
                    return Ok(false);
                }
            } else if !was(WRITABLE) {
                let differs = d.value.is_some_and(|value| !Self::same_value(&inner, value, held, same_string));
                if d.writable == Some(true) || differs {
                    return Ok(false);
                }
            }
        }
        let enumerable = d.enumerable.unwrap_or(was(ENUMERABLE));
        let configurable = d.configurable.unwrap_or(was(CONFIGURABLE));
        let (attributes, held) = if is_accessor && !was(ACCESSOR) {
            let pair = self.pair(&inner, d.get.unwrap_or(undefined), d.set.unwrap_or(undefined))?;
            (flags(false, enumerable, configurable, true), pair)
        } else if is_data && was(ACCESSOR) {
            (flags(d.writable == Some(true), enumerable, configurable, false), d.value.unwrap_or(undefined))
        } else if was(ACCESSOR) {
            // The pair stays and is written in place. Nothing after this can fail: the key is there already.
            for (given, slot) in [(d.get, GET), (d.set, SET)] {
                if let Some(given) = given {
                    inner.store(held, slot, given);
                }
            }
            (flags(false, enumerable, configurable, true), held)
        } else {
            (flags(d.writable.unwrap_or(was(WRITABLE)), enumerable, configurable, false), d.value.unwrap_or(held))
        };
        done(self.hold(&inner, object, key, attributes, held))
    }

    /// The language's SameValue: a number is compared as a number, so that the integer 1 is the double 1.0, NaN is
    /// NaN and 0 is not -0; anything else is the same only if it is the very same thing, except strings and
    /// bigints, which the caller compares.
    fn same_value(scope: &Scope<Value>, a: Local, b: Local, same_string: impl FnOnce(Local, Local) -> bool) -> bool {
        let (x, y) = (scope.get(a), scope.get(b));
        let number = |value: Value| value.as_int32().map(f64::from).or(value.as_f64());
        match (number(x), number(y)) {
            (Some(x), Some(y)) => x.to_bits() == y.to_bits(),
            (None, None) if x == y => true,
            (None, None) => {
                let both = |kind| x.kind() == kind && y.kind() == kind;
                (both(Kind::String) || both(Kind::BigInt)) && same_string(a, b)
            }
            _ => false,
        }
    }

    /// `delete object[key]`: `false`, and nothing changes, for a property that is not configurable.
    pub fn delete(&self, scope: &Scope<Value>, object: Local, key: PropertyKey) -> bool {
        let inner = scope.child();
        match self.held(&inner, object, key) {
            None => return true,
            Some((_, attributes)) if !attributes.contains(CONFIGURABLE) => return false,
            Some(_) => {}
        }
        match key.as_index() {
            Some(index) => self.delete_index(&inner, object, index),
            None => self.delete_own(&inner, object, key),
        };
        true
    }

    /// Every own key in the order script sees: array indices going up, then names, then symbols, each of the
    /// last two in the order they were added.
    pub fn own_property_keys(&self, scope: &Scope<Value>, object: Local) -> Vec<PropertyKey> {
        let index = |(index, _)| PropertyKey::index(index).expect("an element's index");
        let mut keys: Vec<PropertyKey> = self.own_indices(scope, object).into_iter().map(index).collect();
        let named = self.own_keys(scope, object);
        for symbols in [false, true] {
            keys.extend(named.iter().map(|&(key, _)| key).filter(|key| key.is_symbol() == symbols));
        }
        keys
    }

    /// `object[key] = value` with the object itself as the receiver: the object's own property, or the nearest
    /// prototype's, decides. Calls no setter. A store to an array's length cuts or grows the array.
    pub fn set<'s>(
        &self,
        scope: &'s Scope<Value>,
        object: Local,
        key: PropertyKey,
        value: Local,
    ) -> Result<Stored<'s>, OutOfMemory> {
        let setter = scope.immediate(Value::undefined());
        let inner = scope.child();
        let at = inner.immediate(Value::undefined());
        inner.assign(at, object);
        let mut own = true;
        let step = loop {
            let look = inner.child();
            let step = match self.held(&look, at, key) {
                Some((pair, attributes)) if attributes.contains(ACCESSOR) => {
                    scope.assign(setter, look.load(pair, SET));
                    Step::Call
                }
                Some((_, attributes)) if !attributes.contains(WRITABLE) => Step::Refuse,
                Some((_, attributes)) if own => Step::Write(attributes),
                Some(_) => Step::Create,
                None => match self.prototype_of(&look, at) {
                    Some(proto) => {
                        inner.assign(at, proto);
                        Step::Up
                    }
                    None => Step::Create,
                },
            };
            match step {
                Step::Up => own = false,
                step => break step,
            }
        };
        let attributes = match step {
            Step::Call if scope.get(setter).is_heap_pointer() => return Ok(Stored::Setter(setter)),
            Step::Call | Step::Refuse | Step::Up => return Ok(Stored::Refused),
            Step::Write(_) if self.is_array_length(&inner, object, key) => {
                let Some(length) = as_length(scope.get(value)) else { return Ok(Stored::Length) };
                return Ok(match self.set_array_length(&inner, object, length)? {
                    true => Stored::Done,
                    false => Stored::Refused,
                });
            }
            Step::Write(attributes) => attributes,
            Step::Create => Attributes::DATA,
        };
        match self.hold(&inner, object, key, attributes, value) {
            Ok(()) => Ok(Stored::Done),
            Err(DefineError::NotExtensible) => Ok(Stored::Refused),
            Err(DefineError::OutOfMemory) => Err(OutOfMemory),
        }
    }

    /// `Reflect.set(object, key, value, receiver)`: `object` and its prototypes decide whether the store may
    /// happen and whether a setter takes it, and `receiver` is where the value goes. `None` is a receiver that
    /// is not an object.
    pub fn set_with_receiver<'s>(
        &self,
        _scope: &'s Scope<Value>,
        _object: Local,
        _key: PropertyKey,
        _value: Local,
        _receiver: Option<Local>,
    ) -> Result<Stored<'s>, OutOfMemory> {
        todo!("SG2 slice 9")
    }

    /// Whether any object that is a prototype has ever had an element. While this is `false`, a store to an index
    /// the object does not have cannot meet a setter or a read-only element above it, and `set_index` is the
    /// whole of the assignment. Once `true` it stays so, and `set_index` leaves new indices to `set`.
    pub fn any_prototype_has_elements(&self) -> bool {
        self.prototype_elements.get()
    }
}
