//! What the language's operations mean on objects: the internal methods, the conversions that can run a program's
//! code, and the operators' slow paths.
//!
//! Arguments that must survive a call into the program are registers (`&Cell`). A plain value is used at once, or
//! rooted first.
use crate::interp::{intrinsic, primitive_number, primitive_units, Failure, Halt, Hint, Relation, Vm, RESERVE};
use crate::numeric::{Operands, Operator};
use crate::scope::Scope;
use crate::store::{index_of, names, Attrs, Callable, Class, ErrorKind, Key, Kind, OutOfMemory, Own, Store, Word};
use std::cell::Cell;

type R<T> = Result<T, Halt>;

/// The most units `Vm::joined` keeps room for between two additions.
const MOST_KEPT: usize = 1 << 16;

/// The fields of a property descriptor that are present.
#[derive(Clone, Copy)]
pub(crate) struct Descriptor<'a, V> {
    pub(crate) value: Option<&'a Cell<V>>,
    pub(crate) getter: Option<&'a Cell<V>>,
    pub(crate) setter: Option<&'a Cell<V>>,
    pub(crate) writable: Option<bool>,
    pub(crate) enumerable: Option<bool>,
    pub(crate) configurable: Option<bool>,
}

impl<V> Descriptor<'_, V> {
    fn is_accessor(&self) -> bool {
        self.getter.is_some() || self.setter.is_some()
    }

    fn is_data(&self) -> bool {
        self.value.is_some() || self.writable.is_some()
    }
}

impl<S: Store> Vm<S> {
    fn registers(&self) -> &[Cell<S::V>] {
        self.store.registers()
    }

    /// Takes the pending exception and says what it calls itself: its `name`, when it is an object that is not a
    /// function and the name is a string.
    pub fn thrown_name(&self) -> Option<String> {
        let cx = Scope::open(self);
        let thrown = cx.root(self.store.take_pending()).ok()?;
        if !cx.is_object(thrown) || cx.is_callable(thrown) {
            return None;
        }
        match cx.get(thrown, names::NAME) {
            Ok(name) if cx.is_string(name) => Some(String::from_utf16_lossy(&cx.units(name))),
            Ok(_) => None,
            Err(_) => {
                self.store.take_pending();
                None
            }
        }
    }

    // ---- calls ----

    /// `Call(function, this, args)`. `function` is used at once.
    pub(crate) fn call(&self, function: S::V, this: &Cell<S::V>, args: &[&Cell<S::V>]) -> R<S::V> {
        let registers = self.registers();
        let base = self.store.top();
        if base + 2 + args.len() + 4 * RESERVE > registers.len() {
            return Err(self.error(ErrorKind::Range, "Maximum call stack size exceeded"));
        }
        registers[base].set(function);
        registers[base + 1].set(this.get());
        for (i, a) in args.iter().enumerate() {
            registers[base + 2 + i].set(a.get());
        }
        self.store.set_top(base + 2 + args.len());
        let result = self.call_window(base, args.len(), false);
        self.store.set_top(base);
        result
    }

    // ---- own properties ----

    /// The code unit a string wrapper has at an index key.
    fn string_unit(&self, object: S::V, key: Key) -> Option<u16> {
        let Key::Index(i) = key else { return None };
        self.store.with_string(self.store.slot(object, 0), |s| s.get(i as usize).copied())
    }

    /// `[[GetOwnProperty]]` without what must be made: a string wrapper's characters are the caller's to add.
    fn own_stored(&self, object: S::V, key: Key) -> Option<Own<S::V>> {
        if self.is_element_key(self.store.class(object), key) {
            return self.element_at(object, key).map(|value| Own { attrs: Attrs::DATA, value, setter: S::V::undefined() });
        }
        self.own_named(object, key)
    }

    /// As [`Vm::own_stored`], for a caller that has dealt with a typed array's elements.
    fn own_named(&self, object: S::V, key: Key) -> Option<Own<S::V>> {
        if self.store.class(object) == Class::String && key == names::LENGTH {
            let length = self.store.with_string(self.store.slot(object, 0), <[u16]>::len);
            return Some(Own { attrs: Attrs::NONE, value: S::V::number(length as f64), setter: S::V::undefined() });
        }
        let mut own = self.store.own(object, key)?;
        if !own.attrs.accessor() {
            if let Some((env, slot)) = self.shared(object, key) {
                own.value = self.store.env_get(env, 0, slot);
            }
        }
        Some(own)
    }

    /// The parameter an arguments object's element is: its environment and slot there. From when the function
    /// starts until the element is deleted, made an accessor or made read-only.
    fn shared(&self, object: S::V, key: Key) -> Option<(S::V, u16)> {
        if !matches!(key, Key::Index(_)) || self.store.class(object) != Class::Arguments {
            return None;
        }
        let map = self.store.slot(object, 1);
        if !map.is_object() {
            return None;
        }
        let slot = self.store.own(map, key)?.value.as_int32()?;
        Some((self.store.slot(object, 0), slot as u16))
    }

    /// The element is its own from now on.
    fn unshare(&self, object: S::V, key: Key) {
        if self.shared(object, key).is_some() {
            self.store.remove(self.store.slot(object, 1), key);
        }
    }

    fn is_string_index(&self, object: S::V, key: Key) -> bool {
        self.store.class(object) == Class::String && self.string_unit(object, key).is_some()
    }

    /// `[[GetOwnProperty]]`. May allocate (a string wrapper's character), so the object is a register.
    pub(crate) fn own_property(&self, object: &Cell<S::V>, key: Key) -> R<Option<Own<S::V>>> {
        let o = object.get();
        if self.store.class(o) == Class::String {
            if let Some(unit) = self.string_unit(o, key) {
                let value = self.store.new_string(&[unit]).map_err(OutOfMemory::halt)?;
                return Ok(Some(Own { attrs: Attrs::ENUMERABLE, value, setter: S::V::undefined() }));
            }
        }
        Ok(self.own_stored(o, key))
    }

    /// `[[OwnPropertyKeys]]`.
    pub(crate) fn own_keys(&self, object: &Cell<S::V>) -> R<Vec<Key>> {
        let o = object.get();
        let mut keys = Vec::new();
        if self.store.class(o) == Class::String {
            let length = self.store.with_string(self.store.slot(o, 0), <[u16]>::len);
            keys.extend((0..length as u32).map(Key::Index));
            let mut stored = Vec::new();
            self.store.own_keys(o, &mut stored);
            let indices = stored.iter().take_while(|k| matches!(k, Key::Index(_))).count();
            keys.extend(&stored[..indices]);
            keys.push(names::LENGTH);
            keys.extend(&stored[indices..]);
        } else if let Some(size) = self.store.class(o).element_size() {
            let length = self.typed_view(o, size).map_or(0, |view| view.length);
            // A list of this many takes gigabytes: far more than the bytes themselves.
            if length > 1 << 26 {
                return Err(Halt::Unsupported("listing the elements of so long a typed array"));
            }
            Scope::open(self).charge(length as u32)?;
            keys.extend((0..length as u32).map(Key::Index));
            let mut stored = Vec::new();
            self.store.own_keys(o, &mut stored);
            keys.extend(stored);
        } else {
            self.store.own_keys(o, &mut keys);
        }
        Ok(keys)
    }

    // ---- get ----

    /// `[[Get]]` from `object` and its prototypes, with `receiver` as the `this` of a getter.
    pub(crate) fn get_from(&self, object: S::V, key: Key, receiver: &Cell<S::V>) -> R<S::V> {
        let mut o = object;
        loop {
            let class = self.store.class(o);
            if class == Class::String {
                if let Some(unit) = self.string_unit(o, key) {
                    return self.store.new_string(&[unit]).map_err(OutOfMemory::halt);
                }
            }
            if self.is_element_key(class, key) {
                return Ok(self.element_at(o, key).unwrap_or(S::V::undefined()));
            }
            match self.own_named(o, key) {
                Some(p) if !p.attrs.accessor() => return Ok(p.value),
                Some(p) if p.value.is_undefined() => return Ok(S::V::undefined()),
                Some(p) => return self.call(p.value, receiver, &[]),
                None => {
                    o = self.store.proto(o);
                    if !o.is_object() {
                        return Ok(S::V::undefined());
                    }
                }
            }
        }
    }

    /// The prototype a primitive's properties come from.
    fn primitive_proto(&self, kind: Kind) -> Option<usize> {
        Some(match kind {
            Kind::String => intrinsic::STRING_PROTO,
            Kind::Int32 | Kind::Double => intrinsic::NUMBER_PROTO,
            Kind::Bool => intrinsic::BOOLEAN_PROTO,
            Kind::Symbol => intrinsic::SYMBOL_PROTO,
            Kind::BigInt => intrinsic::BIGINT_PROTO,
            Kind::Object | Kind::Undefined | Kind::Null | Kind::Hole => return None,
        })
    }

    /// `GetV`: a property of any value.
    #[inline(never)]
    pub(crate) fn get(&self, base: &Cell<S::V>, key: Key) -> R<S::V> {
        let v = base.get();
        if v.is_object() {
            return self.get_from(v, key, base);
        }
        if v.kind() == Kind::String {
            if key == names::LENGTH {
                return Ok(S::V::number(self.store.with_string(v, <[u16]>::len) as f64));
            }
            if let Key::Index(i) = key {
                if let Some(unit) = self.store.with_string(v, |s| s.get(i as usize).copied()) {
                    return self.store.new_string(&[unit]).map_err(OutOfMemory::halt);
                }
            }
        }
        match self.primitive_proto(v.kind()) {
            Some(proto) => self.get_from(self.registers()[proto].get(), key, base),
            None => Err(self.error(ErrorKind::Type, &format!("Cannot read properties of {}", if v.kind() == Kind::Null { "null" } else { "undefined" }))),
        }
    }

    /// `o[k]`: the object is checked before the key is converted.
    #[inline(never)]
    pub(crate) fn get_element(&self, base: &Cell<S::V>, key: &Cell<S::V>) -> R<S::V> {
        if base.get().is_nullish() {
            return Err(self.error(ErrorKind::Type, &format!("Cannot read properties of {}", if base.get().kind() == Kind::Null { "null" } else { "undefined" })));
        }
        let key = self.to_key(key)?;
        self.get(base, key)
    }

    // ---- for-in ----

    /// The state of a `for-in` loop over `value`, or `undefined` when there is nothing to go through. The keys are
    /// listed once, before the first turn, as V8 lists them: the object's own and then each prototype's, without the
    /// ones that are not enumerable and without a name that something nearer has, enumerable or not.
    #[inline(never)]
    pub(crate) fn for_in_start(&self, value: &Cell<S::V>) -> R<S::V> {
        if value.get().is_nullish() {
            return Ok(S::V::undefined());
        }
        let cx = Scope::open(self);
        let object = self.to_object(value)?;
        let object = cx.root(object)?;
        let holder = cx.root(cx.peek(object))?;
        let list = cx.array()?;
        let met = cx.object_with(cx.null(), Class::Ordinary, 0)?;
        let (mut n, mut first) = (0, true);
        loop {
            let last = !self.store.proto(cx.peek(holder)).is_object();
            for key in self.own_keys(cx.cell(holder)?)? {
                if matches!(key, Key::Symbol(_)) {
                    continue;
                }
                let each = cx.child();
                each.charge(1)?;
                // One object's keys are all different, and the last object's hide nothing.
                if !first && self.store.own(cx.peek(met), key).is_some() {
                    continue;
                }
                let Some(own) = self.own_property(cx.cell(holder)?, key)? else { continue };
                if !last {
                    each.define(met, key, each.boolean(true), Attrs::DATA)?;
                }
                if own.attrs.enumerable() {
                    each.define(list, Key::Index(n), each.key_value(key)?, Attrs::DATA)?;
                    n += 1;
                }
            }
            if last {
                break;
            }
            let each = cx.child();
            let proto = each.root(self.store.proto(cx.peek(holder)))?;
            cx.assign(holder, proto);
            first = false;
        }
        // Slot 0 is the object, 1 the list of keys, and 2 how many of the list are done.
        let state = cx.object_with(cx.null(), Class::Ordinary, 3)?;
        self.store.set_slot(cx.peek(state), 0, cx.peek(object));
        self.store.set_slot(cx.peek(state), 1, cx.peek(list));
        self.store.set_slot(cx.peek(state), 2, S::V::int32(0));
        Ok(cx.peek(state))
    }

    /// The next key of a `for-in` loop, or `None` at the end. A listed key is given when its turn comes if the
    /// object still has a property of that name, its own or inherited, enumerable or not; a name that appeared
    /// after the loop began is not given. The language leaves this open, and this is what V8 does.
    #[inline(never)]
    pub(crate) fn for_in_next(&self, state: &Cell<S::V>) -> R<Option<S::V>> {
        if !state.get().is_object() {
            return Ok(None);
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
            let Some(name) = self.store.own(list, Key::Index(done)).map(|p| p.value) else { continue };
            let name = cx.root(name)?;
            let key = cx.to_key(name)?;
            if self.has(self.store.slot(state.get(), 0), key)? {
                return Ok(Some(cx.peek(name)));
            }
        }
    }

    // ---- has ----

    /// `[[HasProperty]]`.
    #[inline(never)]
    pub(crate) fn has(&self, object: S::V, key: Key) -> R<bool> {
        let mut o = object;
        loop {
            if self.is_element_key(self.store.class(o), key) {
                return Ok(self.element_at(o, key).is_some());
            }
            if self.is_string_index(o, key) || self.own_named(o, key).is_some() {
                return Ok(true);
            }
            o = self.store.proto(o);
            if !o.is_object() {
                return Ok(false);
            }
        }
    }

    // ---- set ----

    /// `[[Set]]` on an object: `false` when the assignment cannot be made.
    pub(crate) fn set(&self, object: &Cell<S::V>, key: Key, value: &Cell<S::V>, receiver: &Cell<S::V>) -> R<bool> {
        let mut o = object.get();
        let own = o.bits() == receiver.get().bits();
        let mut first = true;
        loop {
            if self.is_string_index(o, key) {
                return Ok(false);
            }
            if self.is_element_key(self.store.class(o), key) {
                if o.bits() == receiver.get().bits() {
                    self.put_element_at(receiver, key, value)?;
                    return Ok(true);
                }
                if self.element_at(o, key).is_none() {
                    return Ok(true);
                }
                break;
            }
            match self.own_named(o, key) {
                Some(p) if p.attrs.accessor() => {
                    if p.setter.is_undefined() {
                        return Ok(false);
                    }
                    self.call(p.setter, receiver, &[value])?;
                    return Ok(true);
                }
                Some(p) if !p.attrs.writable() => return Ok(false),
                Some(_) if own && first => return self.put_own(receiver, key, value),
                Some(_) => break,
                None => {
                    o = self.store.proto(o);
                    first = false;
                    if !o.is_object() {
                        break;
                    }
                }
            }
        }
        // A writable data property up the chain, or none: the receiver gets its own.
        let r = receiver.get();
        if !r.is_object() {
            return Ok(false);
        }
        if self.is_string_index(r, key) {
            return Ok(false);
        }
        if self.is_element_key(self.store.class(r), key) {
            return self.create_data(receiver, key, value);
        }
        match self.own_stored(r, key) {
            Some(p) if p.attrs.accessor() || !p.attrs.writable() => Ok(false),
            Some(_) => self.put_own(receiver, key, value),
            None => self.create_data(receiver, key, value),
        }
    }

    /// Stores into a writable data property the object has.
    fn put_own(&self, object: &Cell<S::V>, key: Key, value: &Cell<S::V>) -> R<bool> {
        let o = object.get();
        if self.store.class(o) == Class::Array && key == names::LENGTH {
            return self.set_array_length(object, value);
        }
        if let Some((env, slot)) = self.shared(o, key) {
            self.store.env_set(env, 0, slot, value.get());
        }
        self.store.put(o, key, value.get());
        Ok(true)
    }

    /// `CreateDataProperty`: a new own property as an assignment makes it.
    pub(crate) fn create_data(&self, object: &Cell<S::V>, key: Key, value: &Cell<S::V>) -> R<bool> {
        let o = object.get();
        if self.is_string_index(o, key) {
            return Ok(false);
        }
        if self.is_element_key(self.store.class(o), key) {
            if self.element_at(o, key).is_none() {
                return Ok(false);
            }
            self.put_element_at(object, key, value)?;
            return Ok(true);
        }
        match self.own_stored(o, key) {
            Some(p) if !p.attrs.configurable() => return Ok(false),
            Some(_) => {}
            None if !self.store.extensible(o) => return Ok(false),
            None => {}
        }
        if self.store.class(o) == Class::Array {
            if key == names::LENGTH {
                return Ok(false);
            }
            if let Key::Index(i) = key {
                if i >= self.store.length(o) && !self.store.length_writable(o) {
                    return Ok(false);
                }
            }
        }
        self.store.define_data(object, key, Attrs::DATA, value).map_err(OutOfMemory::halt)?;
        if let Some((env, slot)) = self.shared(object.get(), key) {
            self.store.env_set(env, 0, slot, value.get());
        }
        Ok(true)
    }

    /// An array's `length = value`.
    fn set_array_length(&self, array: &Cell<S::V>, value: &Cell<S::V>) -> R<bool> {
        let refuse = |kind, why: &str| Err(self.error(kind, &format!("Failed to set the 'length' property on 'Array': {why}")));
        let v = if value.get().is_object() { self.to_primitive(value, Hint::Number)? } else { value.get() };
        let number = match primitive_number(&self.store, v) {
            Some(d) => d,
            None if v.kind() == Kind::BigInt => return refuse(ErrorKind::Type, "Cannot convert a BigInt value to a number"),
            None => return refuse(ErrorKind::Type, "Cannot convert a Symbol value to a number"),
        };
        let length = number as u32;
        if f64::from(length) != number {
            return refuse(ErrorKind::Range, "Invalid array length");
        }
        let a = array.get();
        if length == self.store.length(a) {
            return Ok(true);
        }
        if !self.store.length_writable(a) {
            return Ok(false);
        }
        // Elements go from the top down, and the first that cannot be deleted stops it.
        let stop = self.store.last_fixed_index(a, length).map_or(length, |i| i + 1);
        self.store.set_length(a, stop);
        Ok(stop == length)
    }

    /// An assignment to a property of any value. In strict code one that cannot be made throws.
    #[inline(never)]
    pub(crate) fn assign(&self, base: &Cell<S::V>, key: Key, value: &Cell<S::V>, strict: bool) -> R<()> {
        let v = base.get();
        let done = if v.is_object() {
            self.set(base, key, value, base)?
        } else {
            match self.primitive_proto(v.kind()) {
                None => {
                    return Err(self.error(ErrorKind::Type, &format!("Cannot set properties of {}", if v.kind() == Kind::Null { "null" } else { "undefined" })));
                }
                Some(proto) => {
                    let own = v.kind() == Kind::String && (key == names::LENGTH || matches!(key, Key::Index(i) if self.store.with_string(v, |s| (i as usize) < s.len())));
                    !own && self.set(&self.registers()[proto], key, value, base)?
                }
            }
        };
        if !done && strict {
            return Err(self.error(ErrorKind::Type, "Cannot assign to a read-only property"));
        }
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn set_element(&self, base: &Cell<S::V>, key: &Cell<S::V>, value: &Cell<S::V>, strict: bool) -> R<()> {
        if base.get().is_nullish() {
            return Err(self.error(ErrorKind::Type, &format!("Cannot set properties of {}", if base.get().kind() == Kind::Null { "null" } else { "undefined" })));
        }
        let key = self.to_key(key)?;
        self.assign(base, key, value, strict)
    }

    // ---- delete ----

    /// `[[Delete]]`.
    pub(crate) fn delete(&self, object: &Cell<S::V>, key: Key) -> R<bool> {
        let o = object.get();
        if self.is_string_index(o, key) {
            return Ok(false);
        }
        if self.is_element_key(self.store.class(o), key) {
            return Ok(self.element_at(o, key).is_none());
        }
        match self.own_stored(o, key) {
            None => Ok(true),
            Some(p) if !p.attrs.configurable() => Ok(false),
            Some(_) => {
                self.unshare(o, key);
                self.store.remove(o, key);
                Ok(true)
            }
        }
    }

    /// The `delete` operator on any value.
    #[inline(never)]
    pub(crate) fn delete_from(&self, base: &Cell<S::V>, key: Key, strict: bool) -> R<bool> {
        let v = base.get();
        let done = if v.is_object() {
            self.delete(base, key)?
        } else if v.is_nullish() {
            return Err(self.error(ErrorKind::Type, "Cannot convert undefined or null to object"));
        } else {
            // A primitive's own properties are a string's length and characters.
            !(v.kind() == Kind::String && (key == names::LENGTH || matches!(key, Key::Index(i) if self.store.with_string(v, |s| (i as usize) < s.len()))))
        };
        if !done && strict {
            return Err(self.error(ErrorKind::Type, "Cannot delete a property that is not configurable"));
        }
        Ok(done)
    }

    // ---- define ----

    /// `SetFunctionName`, for a function whose key is only known when the code runs.
    #[inline(never)]
    pub(crate) fn name_function(&self, function: &Cell<S::V>, key: Key, kind: i8) -> R<()> {
        let cx = Scope::open(self);
        let f = cx.root(function.get())?;
        let name = cx.key_value(key)?;
        let mut units: Vec<u16> = match kind {
            1 => "get ",
            2 => "set ",
            _ => "",
        }
        .encode_utf16()
        .collect();
        if matches!(key, Key::Symbol(_)) {
            // A symbol names a function by its description in brackets, and one without a description not at all.
            let description = cx.symbol_description(name)?;
            if !cx.is_undefined(description) {
                units.push(91);
                units.extend(cx.units(description));
                units.push(93);
            }
        } else {
            units.extend(cx.units(name));
        }
        cx.define(f, names::NAME, cx.string_units(&units)?, Attrs::CONFIGURABLE)
    }

    /// `class f extends parent`: the class's prototype object inherits from the parent's, and the class from the
    /// parent. `extends null` leaves the class a plain function.
    #[inline(never)]
    pub(crate) fn inherit(&self, f: &Cell<S::V>, proto: &Cell<S::V>, parent: &Cell<S::V>) -> R<()> {
        if parent.get().kind() == Kind::Null {
            self.store.set_proto(proto.get(), S::V::null());
            return Ok(());
        }
        if !self.is_constructor(parent.get()) {
            return Err(self.error(ErrorKind::Type, "Class extends value is not a constructor or null"));
        }
        let above = self.get(parent, names::PROTOTYPE)?;
        if !above.is_object() && above.kind() != Kind::Null {
            return Err(self.error(ErrorKind::Type, "Class extends value does not have valid prototype property"));
        }
        self.store.set_proto(proto.get(), above);
        self.store.set_proto(f.get(), parent.get());
        Ok(())
    }

    /// `Construct(f, list, target)` for a list that code cannot have changed: an arguments object or an array.
    #[inline(never)]
    pub(crate) fn construct_list(&self, f: &Cell<S::V>, target: &Cell<S::V>, list: &Cell<S::V>) -> R<S::V> {
        if !self.is_constructor(f.get()) {
            return Err(self.error(ErrorKind::Type, "Super constructor is not a constructor"));
        }
        let cx = Scope::open(self);
        let (f, target, list) = (cx.root(f.get())?, cx.root(target.get())?, cx.root(list.get())?);
        let length = cx.to_number(cx.get(list, names::LENGTH)?)? as u32;
        let mut args = Vec::new();
        for i in 0..length {
            args.push(cx.get(list, Key::Index(i))?);
        }
        let made = cx.construct_as(f, target, &args)?;
        Ok(cx.peek(made))
    }

    /// A class's method, half of an accessor, or field (`DefinePropertyOrThrow`, `CreateDataPropertyOrThrow`).
    #[inline(never)]
    pub(crate) fn define_member(&self, object: &Cell<S::V>, key: Key, value: &Cell<S::V>, kind: i8) -> R<()> {
        let none = Descriptor { value: None, getter: None, setter: None, writable: None, enumerable: Some(kind == 3), configurable: Some(true) };
        let desc = match kind {
            1 => Descriptor { getter: Some(value), ..none },
            2 => Descriptor { setter: Some(value), ..none },
            _ => Descriptor { value: Some(value), writable: Some(true), ..none },
        };
        if self.define_own(object, key, &desc)? {
            Ok(())
        } else {
            Err(self.error(ErrorKind::Type, "Cannot redefine property"))
        }
    }

    /// The key that a private name's value, as a class's code holds it, stands for.
    fn private_key(name: S::V) -> Key {
        Key::Private(name.as_int32().unwrap_or(0) as u32)
    }

    /// `object.#name`. Only the object itself is asked, and anything that is not an object has none.
    #[inline(never)]
    pub(crate) fn private_get(&self, object: &Cell<S::V>, name: S::V) -> R<S::V> {
        let found = if object.get().is_object() { self.store.own(object.get(), Self::private_key(name)) } else { None };
        match found {
            None => Err(self.error(ErrorKind::Type, "Cannot read private member from an object whose class did not declare it")),
            Some(p) if !p.attrs.accessor() => Ok(p.value),
            Some(p) if p.value.is_undefined() => Err(self.error(ErrorKind::Type, "Private member was defined without a getter")),
            Some(p) => self.call(p.value, object, &[]),
        }
    }

    /// `object.#name = value`. A method cannot be written, nor an accessor with no setter.
    #[inline(never)]
    pub(crate) fn private_set(&self, object: &Cell<S::V>, name: S::V, value: &Cell<S::V>) -> R<()> {
        let key = Self::private_key(name);
        let found = if object.get().is_object() { self.store.own(object.get(), key) } else { None };
        match found {
            None => Err(self.error(ErrorKind::Type, "Cannot write private member to an object whose class did not declare it")),
            Some(p) if !p.attrs.accessor() && p.attrs.writable() => {
                self.store.put(object.get(), key, value.get());
                Ok(())
            }
            Some(p) if !p.attrs.accessor() => Err(self.error(ErrorKind::Type, "Private method is not writable")),
            Some(p) if p.setter.is_undefined() => Err(self.error(ErrorKind::Type, "Private member was defined without a setter")),
            Some(p) => self.call(p.setter, object, &[value]).map(|_| ()),
        }
    }

    /// Gives `object` a private field, or a private method (which cannot be written). An object has each name at
    /// most once. Whether the object can be extended is not asked: Chrome does not ask either.
    #[inline(never)]
    pub(crate) fn private_define(&self, object: &Cell<S::V>, name: S::V, value: &Cell<S::V>, field: bool) -> R<()> {
        let key = Self::private_key(name);
        if self.store.own(object.get(), key).is_some() {
            return Err(self.error(ErrorKind::Type, "Cannot initialize a private member twice on the same object"));
        }
        let attrs = if field { Attrs::WRITABLE } else { Attrs::NONE };
        self.store.define_data(object, key, attrs, value).map_err(OutOfMemory::halt)
    }

    /// Gives `object` a private accessor; either function may be `undefined`.
    #[inline(never)]
    pub(crate) fn private_define_accessor(&self, object: &Cell<S::V>, name: S::V, getter: &Cell<S::V>, setter: &Cell<S::V>) -> R<()> {
        let key = Self::private_key(name);
        if self.store.own(object.get(), key).is_some() {
            return Err(self.error(ErrorKind::Type, "Cannot initialize a private member twice on the same object"));
        }
        self.store.define_accessor(object, key, Attrs::ACCESSOR, getter, setter).map_err(OutOfMemory::halt)
    }

    /// `#name in object`.
    pub(crate) fn private_has(&self, object: S::V, name: S::V) -> R<bool> {
        if !object.is_object() {
            return Err(self.error(ErrorKind::Type, "Cannot use 'in' operator to search for a private member in a value that is not an object"));
        }
        Ok(self.store.own(object, Self::private_key(name)).is_some())
    }

    /// A literal's getter or setter: the other half of an accessor already there is kept.
    #[inline(never)]
    pub(crate) fn define_half(&self, object: &Cell<S::V>, key: Key, function: &Cell<S::V>, getter: bool) -> R<()> {
        let cx = Scope::open(self);
        let other = match self.store.own(object.get(), key) {
            Some(p) if p.attrs.accessor() => cx.root(if getter { p.setter } else { p.value })?,
            _ => cx.undefined(),
        };
        let other = cx.cell(other)?;
        let (get, set) = if getter { (function, other) } else { (other, function) };
        let attrs = Attrs::ACCESSOR.with(Attrs::ENUMERABLE).with(Attrs::CONFIGURABLE);
        self.store.define_accessor(object, key, attrs, get, set).map_err(OutOfMemory::halt)
    }

    /// `[[DefineOwnProperty]]`, with what an arguments object adds: a value given to an element that is a parameter
    /// is the parameter's too, and an accessor or a read-only element is a parameter no longer.
    pub(crate) fn define_own(&self, object: &Cell<S::V>, key: Key, desc: &Descriptor<'_, S::V>) -> R<bool> {
        if self.shared(object.get(), key).is_none() {
            return self.define_ordinary(object, key, desc);
        }
        if !self.define_ordinary(object, key, desc)? {
            return Ok(false);
        }
        // Read again: the definition may have moved the heap.
        if let (Some(value), false, Some((env, slot))) = (desc.value, desc.is_accessor(), self.shared(object.get(), key)) {
            self.store.env_set(env, 0, slot, value.get());
        }
        if desc.is_accessor() || desc.writable == Some(false) {
            self.unshare(object.get(), key);
        }
        Ok(true)
    }

    /// `ValidateAndApplyPropertyDescriptor`, with what arrays add.
    fn define_ordinary(&self, object: &Cell<S::V>, key: Key, desc: &Descriptor<'_, S::V>) -> R<bool> {
        let o = object.get();
        let class = self.store.class(o);
        if class == Class::Array && key == names::LENGTH {
            return self.define_array_length(object, desc);
        }
        if class == Class::String && (key == names::LENGTH || self.string_unit(o, key).is_some()) {
            // Fixed: only a description of what is there is accepted.
            let same_value = match (desc.value, self.own_property(object, key)?) {
                (Some(v), Some(p)) => self.same_value(v.get(), p.value)?,
                _ => true,
            };
            let index = key != names::LENGTH;
            return Ok(!desc.is_accessor() && desc.configurable != Some(true) && desc.enumerable.is_none_or(|e| e == index) && desc.writable != Some(true) && same_value);
        }
        if self.is_element_key(self.store.class(o), key) {
            let refused = [desc.configurable, desc.enumerable, desc.writable].contains(&Some(false));
            if self.element_at(o, key).is_none() || refused || desc.is_accessor() {
                return Ok(false);
            }
            if let Some(value) = desc.value {
                self.put_element_at(object, key, value)?;
            }
            return Ok(true);
        }
        let cx = Scope::open(self);
        let undefined = cx.cell(cx.undefined())?;
        let Some(current) = self.own_stored(o, key) else {
            if !self.store.extensible(o) {
                return Ok(false);
            }
            if class == Class::Array {
                if let Key::Index(i) = key {
                    if i >= self.store.length(o) && !self.store.length_writable(o) {
                        return Ok(false);
                    }
                }
            }
            let mut attrs = Attrs::NONE;
            for (on, bit) in [(desc.enumerable, Attrs::ENUMERABLE), (desc.configurable, Attrs::CONFIGURABLE)] {
                if on == Some(true) {
                    attrs = attrs.with(bit);
                }
            }
            if desc.is_accessor() {
                let done = self.store.define_accessor(object, key, attrs.with(Attrs::ACCESSOR), desc.getter.unwrap_or(undefined), desc.setter.unwrap_or(undefined));
                done.map_err(OutOfMemory::halt)?;
            } else {
                if desc.writable == Some(true) {
                    attrs = attrs.with(Attrs::WRITABLE);
                }
                self.store.define_data(object, key, attrs, desc.value.unwrap_or(undefined)).map_err(OutOfMemory::halt)?;
            }
            return Ok(true);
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
        let mut attrs = was;
        for (on, bit) in [(desc.enumerable, Attrs::ENUMERABLE), (desc.configurable, Attrs::CONFIGURABLE)] {
            match on {
                Some(true) => attrs = attrs.with(bit),
                Some(false) => attrs = attrs.without(bit),
                None => {}
            }
        }
        // The halves and the value that stay are rooted before anything is stored.
        let (kept_value, kept_setter) = (cx.root(current.value)?, cx.root(current.setter)?);
        let (kept_value, kept_setter) = (cx.cell(kept_value)?, cx.cell(kept_setter)?);
        if desc.is_accessor() {
            let attrs = attrs.with(Attrs::ACCESSOR).without(Attrs::WRITABLE);
            let (getter, setter) = if was.accessor() {
                (desc.getter.unwrap_or(kept_value), desc.setter.unwrap_or(kept_setter))
            } else {
                (desc.getter.unwrap_or(undefined), desc.setter.unwrap_or(undefined))
            };
            self.store.define_accessor(object, key, attrs, getter, setter).map_err(OutOfMemory::halt)?;
        } else if desc.is_data() && was.accessor() {
            let mut attrs = attrs.without(Attrs::ACCESSOR);
            if desc.writable == Some(true) {
                attrs = attrs.with(Attrs::WRITABLE);
            }
            self.store.define_data(object, key, attrs, desc.value.unwrap_or(undefined)).map_err(OutOfMemory::halt)?;
        } else if was.accessor() {
            self.store.define_accessor(object, key, attrs, kept_value, kept_setter).map_err(OutOfMemory::halt)?;
        } else {
            match desc.writable {
                Some(true) => attrs = attrs.with(Attrs::WRITABLE),
                Some(false) => attrs = attrs.without(Attrs::WRITABLE),
                None => {}
            }
            self.store.define_data(object, key, attrs, desc.value.unwrap_or(kept_value)).map_err(OutOfMemory::halt)?;
        }
        Ok(true)
    }

    fn define_array_length(&self, array: &Cell<S::V>, desc: &Descriptor<'_, S::V>) -> R<bool> {
        if desc.is_accessor() || desc.configurable == Some(true) || desc.enumerable == Some(true) {
            // The value is still converted first, as the specification orders it.
            if let Some(v) = desc.value {
                self.array_length_of(v)?;
            }
            return Ok(false);
        }
        let mut done = true;
        if let Some(v) = desc.value {
            let length = self.array_length_of(v)?;
            let a = array.get();
            if length != self.store.length(a) {
                if !self.store.length_writable(a) {
                    return Ok(false);
                }
                let cx = Scope::open(self);
                let number = cx.cell(cx.number(length.into()))?;
                done = self.set_array_length(array, number)?;
            }
        }
        match desc.writable {
            Some(true) if !self.store.length_writable(array.get()) => return Ok(false),
            Some(false) => self.store.freeze_length(array.get()),
            _ => {}
        }
        Ok(done)
    }

    /// `ToUint32(v)`, which must equal `ToNumber(v)`.
    fn array_length_of(&self, value: &Cell<S::V>) -> R<u32> {
        let length = crate::convert::to_int32(self.to_number(value)?) as u32;
        let number = self.to_number(value)?;
        if f64::from(length) != number {
            return Err(self.error(ErrorKind::Range, "Invalid array length"));
        }
        Ok(length)
    }

    // ---- conversions ----

    /// `SameValue`.
    pub(crate) fn same_value(&self, a: S::V, b: S::V) -> R<bool> {
        let number = |v: S::V| matches!(v.kind(), Kind::Int32 | Kind::Double);
        if number(a) && number(b) {
            let (x, y) = (primitive_number(&self.store, a).unwrap_or(f64::NAN), primitive_number(&self.store, b).unwrap_or(f64::NAN));
            return Ok(x.to_bits() == y.to_bits() || x.is_nan() && y.is_nan());
        }
        if a.kind() == Kind::String && b.kind() == Kind::String {
            return Ok(self.store.with_string(a, |a| self.store.with_string(b, |b| a == b)));
        }
        if a.kind() == Kind::BigInt && b.kind() == Kind::BigInt {
            return self.same_bigint(a, b);
        }
        Ok(a.bits() == b.bits())
    }

    /// `ToPrimitive` of an object.
    #[inline(never)]
    pub(crate) fn to_primitive(&self, value: &Cell<S::V>, hint: Hint) -> R<S::V> {
        if !value.get().is_object() {
            return Ok(value.get());
        }
        let exotic = self.get(value, Key::TO_PRIMITIVE)?;
        if !exotic.is_nullish() {
            if self.store.callable(exotic).is_none() {
                return Err(self.error(ErrorKind::Type, "Symbol.toPrimitive is not a function"));
            }
            let cx = Scope::open(self);
            let method = cx.root(exotic)?;
            let hint = cx.string(match hint {
                Hint::Default => "default",
                Hint::Number => "number",
                Hint::String => "string",
            })?;
            let result = self.call(cx.peek(method), value, &[cx.cell(hint)?])?;
            if result.is_object() {
                return Err(self.error(ErrorKind::Type, "Cannot convert object to primitive value"));
            }
            return Ok(result);
        }
        let order = if hint == Hint::String { [names::TO_STRING, names::VALUE_OF] } else { [names::VALUE_OF, names::TO_STRING] };
        for name in order {
            let method = self.get(value, name)?;
            if self.store.callable(method).is_some() {
                let result = self.call(method, value, &[])?;
                if !result.is_object() {
                    return Ok(result);
                }
            }
        }
        Err(self.error(ErrorKind::Type, "Cannot convert object to primitive value"))
    }

    /// `ToNumber`.
    pub(crate) fn to_number(&self, value: &Cell<S::V>) -> R<f64> {
        let v = self.to_primitive(value, Hint::Number)?;
        match primitive_number(&self.store, v) {
            Some(d) => Ok(d),
            None if v.kind() == Kind::Symbol => Err(self.error(ErrorKind::Type, "Cannot convert a Symbol value to a number")),
            None => Err(self.error(ErrorKind::Type, "Cannot convert a BigInt value to a number")),
        }
    }

    /// `ToString`, as code units.
    pub(crate) fn to_units(&self, value: &Cell<S::V>) -> R<Vec<u16>> {
        let v = self.to_primitive(value, Hint::String)?;
        match primitive_units(&self.store, v) {
            Some(units) => Ok(units),
            None if v.kind() == Kind::BigInt => self.bigint_units(v),
            None => Err(self.error(ErrorKind::Type, "Cannot convert a Symbol value to a string")),
        }
    }

    /// `ToString`, as a string value.
    pub(crate) fn to_string(&self, value: &Cell<S::V>) -> R<S::V> {
        if value.get().kind() == Kind::String {
            return Ok(value.get());
        }
        let v = self.to_primitive(value, Hint::String)?;
        if v.kind() == Kind::String {
            return Ok(v);
        }
        match primitive_units(&self.store, v) {
            Some(units) => self.store.new_string(&units).map_err(OutOfMemory::halt),
            None if v.kind() == Kind::BigInt => self.store.new_string(&self.bigint_units(v)?).map_err(OutOfMemory::halt),
            None => Err(self.error(ErrorKind::Type, "Cannot convert a Symbol value to a string")),
        }
    }

    /// `ToObject`.
    #[inline(never)]
    pub(crate) fn to_object(&self, value: &Cell<S::V>) -> R<S::V> {
        let v = value.get();
        let (proto, class) = match v.kind() {
            Kind::Object => return Ok(v),
            Kind::String => (intrinsic::STRING_PROTO, Class::String),
            Kind::Int32 | Kind::Double => (intrinsic::NUMBER_PROTO, Class::Number),
            Kind::Bool => (intrinsic::BOOLEAN_PROTO, Class::Boolean),
            Kind::Symbol => (intrinsic::SYMBOL_PROTO, Class::Symbol),
            Kind::BigInt => (intrinsic::BIGINT_PROTO, Class::BigInt),
            Kind::Undefined | Kind::Null | Kind::Hole => return Err(self.error(ErrorKind::Type, "Cannot convert undefined or null to object")),
        };
        let object = self.store.new_object(&self.registers()[proto], class, 1).map_err(OutOfMemory::halt)?;
        self.store.set_slot(object, 0, value.get());
        Ok(object)
    }

    /// `ToPropertyKey`.
    #[inline(never)]
    pub(crate) fn to_key(&self, value: &Cell<S::V>) -> R<Key> {
        let v = value.get();
        if let Some(i) = v.as_int32() {
            if i >= 0 {
                return Ok(Key::Index(i as u32));
            }
        }
        let units = match v.kind() {
            Kind::String => self.store.with_string(v, <[u16]>::to_vec),
            Kind::Symbol => return Ok(self.store.symbol_key(v)),
            Kind::Object => {
                // `ToPrimitive` may answer with a symbol.
                let cx = Scope::open(self);
                let primitive = cx.root(self.to_primitive(value, Hint::String)?)?;
                return self.to_key(cx.cell(primitive)?);
            }
            _ => self.to_units(value)?,
        };
        match index_of(&units) {
            Some(i) => Ok(Key::Index(i)),
            None => self.store.intern(&units).map(Key::Name).map_err(OutOfMemory::halt),
        }
    }

    // ---- operators ----

    /// A number from any value. `value` is used at once.
    #[inline(never)]
    pub(crate) fn number_of(&self, value: S::V) -> R<f64> {
        match primitive_number(&self.store, value) {
            Some(d) => Ok(d),
            None => {
                let cx = Scope::open(self);
                self.to_number(cx.cell(cx.root(value)?)?)
            }
        }
    }

    /// `ToString` of any value, as a string value.
    #[inline(never)]
    pub(crate) fn string_of(&self, value: S::V) -> R<S::V> {
        let cx = Scope::open(self);
        self.to_string(cx.cell(cx.root(value)?)?)
    }

    /// `+` when either side is a string or an object.
    #[inline(never)]
    pub(crate) fn add_values(&self, a: S::V, b: S::V) -> R<S::V> {
        let cx = Scope::open(self);
        let (a, b) = (cx.cell(cx.root(a)?)?, cx.cell(cx.root(b)?)?);
        if a.get().is_object() {
            a.set(self.to_primitive(a, Hint::Default)?);
        }
        if b.get().is_object() {
            b.set(self.to_primitive(b, Hint::Default)?);
        }
        if a.get().kind() != Kind::String && b.get().kind() != Kind::String {
            return Ok(match self.operands(Operator::Add, a.get(), b.get())? {
                Operands::Numbers(x, y) => S::V::number(x + y),
                Operands::Done(v) => v,
            });
        }
        // Nothing is added to the other side: it is the answer, as a string.
        let empty = |v: S::V| v.kind() == Kind::String && self.store.with_string(v, <[u16]>::is_empty);
        if empty(a.get()) || empty(b.get()) {
            self.charge(1)?;
            return self.to_string(if empty(a.get()) { b } else { a });
        }
        // Both are measured before either is copied. Only what is no string yet is written out first.
        let written = |v: &Cell<S::V>| if v.get().kind() == Kind::String { Ok(None) } else { self.to_units(v).map(Some) };
        let sides = [(a, written(a)?), (b, written(b)?)];
        let [x, y] = sides.each_ref().map(|(v, units)| match units {
            Some(units) => units.len(),
            None => self.store.with_string(v.get(), <[u16]>::len),
        });
        if !crate::convert::string_fits(x.checked_add(y)) {
            return Err(self.error(ErrorKind::Range, "Invalid string length"));
        }
        // The copy is work a long loop of small additions never shows otherwise.
        self.charge(1 + ((x + y) >> 6) as u32)?;
        let mut joined = self.joined.take();
        joined.reserve(x + y);
        for (v, units) in &sides {
            match units {
                Some(units) => joined.extend_from_slice(units),
                None => self.store.with_string(v.get(), |units| joined.extend_from_slice(units)),
            }
        }
        let sum = self.store.new_string(&joined).map_err(OutOfMemory::halt);
        if joined.capacity() <= MOST_KEPT {
            joined.clear();
            self.joined.set(joined);
        }
        sum
    }

    /// `<`, `<=`, `>` and `>=` on values that are not both numbers. The left side is converted first.
    #[inline(never)]
    pub(crate) fn relation(&self, a: S::V, b: S::V, relation: Relation) -> R<bool> {
        let cx = Scope::open(self);
        let (a, b) = (cx.cell(cx.root(a)?)?, cx.cell(cx.root(b)?)?);
        if a.get().is_object() {
            a.set(self.to_primitive(a, Hint::Number)?);
        }
        if b.get().is_object() {
            // As in Chrome: right of a BigInt an object becomes a number or a BigInt, so a text it gives is read as a
            // number (`2n > ['1.5']`). A text that stands there itself is read as a BigInt.
            b.set(if a.get().kind() == Kind::BigInt { self.numeric(b.get())? } else { self.to_primitive(b, Hint::Number)? });
        }
        if a.get().kind() == Kind::String && b.get().kind() == Kind::String {
            return Ok(self.store.with_string(a.get(), |x| {
                self.store.with_string(b.get(), |y| match relation {
                    Relation::Less => x < y,
                    Relation::LessEqual => x <= y,
                    Relation::Greater => x > y,
                    Relation::GreaterEqual => x >= y,
                })
            }));
        }
        if a.get().kind() == Kind::BigInt || b.get().kind() == Kind::BigInt {
            return self.numeric_relation(a.get(), b.get(), relation);
        }
        let x = self.to_number(a)?;
        let y = self.to_number(b)?;
        Ok(match relation {
            Relation::Less => x < y,
            Relation::LessEqual => x <= y,
            Relation::Greater => x > y,
            Relation::GreaterEqual => x >= y,
        })
    }

    /// `===`.
    #[inline(never)]
    pub(crate) fn strict_equal(&self, a: S::V, b: S::V) -> R<bool> {
        let number = |v: S::V| matches!(v.kind(), Kind::Int32 | Kind::Double);
        if number(a) && number(b) {
            return Ok(primitive_number(&self.store, a) == primitive_number(&self.store, b));
        }
        if a.kind() == Kind::String && b.kind() == Kind::String {
            return Ok(a.bits() == b.bits() || self.store.with_string(a, |a| self.store.with_string(b, |b| a == b)));
        }
        if a.kind() == Kind::BigInt && b.kind() == Kind::BigInt {
            return self.same_bigint(a, b);
        }
        Ok(a.bits() == b.bits())
    }

    /// `==`.
    #[inline(never)]
    pub(crate) fn loose_equal(&self, a: S::V, b: S::V) -> R<bool> {
        let (x, y) = (a.kind(), b.kind());
        let nullish = |k| matches!(k, Kind::Undefined | Kind::Null);
        if nullish(x) || nullish(y) {
            return Ok(nullish(x) && nullish(y));
        }
        if x == y || x == Kind::Int32 && y == Kind::Double || x == Kind::Double && y == Kind::Int32 {
            return self.strict_equal(a, b);
        }
        if x == Kind::Object || y == Kind::Object {
            // An object against a primitive: the object becomes one, and the comparison starts again.
            let cx = Scope::open(self);
            let (a, b) = (cx.cell(cx.root(a)?)?, cx.cell(cx.root(b)?)?);
            let object = if x == Kind::Object { a } else { b };
            object.set(self.to_primitive(object, Hint::Default)?);
            return self.loose_equal(a.get(), b.get());
        }
        if x == Kind::Symbol || y == Kind::Symbol {
            return Ok(false);
        }
        if x == Kind::BigInt || y == Kind::BigInt {
            return self.numeric_equal(a, b);
        }
        // Different types of primitive are compared as numbers.
        Ok(primitive_number(&self.store, a) == primitive_number(&self.store, b))
    }

    /// `a instanceof b` (`InstanceofOperator`).
    ///
    /// A bound function hands the question to the function it stands for, which is asked from the start: for its
    /// own `@@hasInstance` first. That is a loop here, so a long chain of binds costs no stack. Where the method
    /// found is the realm's `Function.prototype[@@hasInstance]`, what it would do is done in place.
    #[inline(never)]
    pub(crate) fn instance_of(&self, a: &Cell<S::V>, b: &Cell<S::V>) -> R<bool> {
        let cx = Scope::open(self);
        let b = cx.cell(cx.root(b.get())?)?;
        loop {
            if !b.get().is_object() {
                return Err(self.error(ErrorKind::Type, "Right-hand side of 'instanceof' is not an object"));
            }
            let method = self.get(b, Key::HAS_INSTANCE)?;
            let ordinary = matches!(self.store.callable(method), Some(Callable::Native(n)) if n == self.has_instance.get());
            if !method.is_nullish() && !ordinary {
                let result = self.call(method, b, &[a])?;
                return Ok(crate::interp::truthy(&self.store, result));
            }
            if self.store.callable(b.get()).is_none() {
                if ordinary {
                    return Ok(false);
                }
                return Err(self.error(ErrorKind::Type, "Right-hand side of 'instanceof' is not callable"));
            }
            match self.stands_for(b.get()) {
                Some(target) => {
                    cx.charge(1)?;
                    b.set(target);
                }
                None => return self.in_prototype_chain(b, a),
            }
        }
    }

    /// `OrdinaryHasInstance(constructor, value)`.
    pub(crate) fn ordinary_has_instance(&self, constructor: &Cell<S::V>, value: &Cell<S::V>) -> R<bool> {
        if self.store.callable(constructor.get()).is_none() {
            return Ok(false);
        }
        if let Some(target) = self.stands_for(constructor.get()) {
            let cx = Scope::open(self);
            return self.instance_of(value, cx.cell(cx.root(target)?)?);
        }
        self.in_prototype_chain(constructor, value)
    }

    /// The end of `OrdinaryHasInstance`, for a function that stands for no other.
    fn in_prototype_chain(&self, constructor: &Cell<S::V>, value: &Cell<S::V>) -> R<bool> {
        if !value.get().is_object() {
            return Ok(false);
        }
        let proto = self.get(constructor, names::PROTOTYPE)?;
        if !proto.is_object() {
            return Err(self.error(ErrorKind::Type, "Function has non-object prototype in instanceof check"));
        }
        let mut o = self.store.proto(value.get());
        while o.is_object() {
            if o.bits() == proto.bits() {
                return Ok(true);
            }
            o = self.store.proto(o);
        }
        Ok(false)
    }
}
