//! Rooted values for native code: what the built-in library and the runtime's own slow paths are written with.
//!
//! A [`Local`] names a register above the running frames, so the collector keeps what it holds current. A [`Scope`]
//! gives them out and takes them all back when it ends. Nothing here hands out a heap value that outlives the next
//! allocation: [`Scope::peek`] is for tests of kind and for numbers.
use crate::host::{Side, TagForm, Zone};
use crate::interp::{intrinsic, Bridge, utf16, Failure, Halt, Hint, NativeFn, Vm, FUEL, RESERVE};
use crate::runtime::Descriptor;
use crate::store::{Attrs, BytesInfo, Callable, Class, Cursor, ErrorKind, Key, Kind, OutOfMemory, Put, Store, Word};
use crate::typed::View;
use sg_bigint::{BigInt, Error, Meter, Ref};
use std::cell::Cell;
use std::marker::PhantomData;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Repr {
    /// A register.
    Slot(u32),
    Undefined,
    Null,
    Bool(bool),
    Int(i32),
    Double(f64),
}

/// A value that stays valid while its scope lives: a rooted register, or a value that needs no root.
#[derive(Clone, Copy, Debug)]
pub struct Local<'s> {
    repr: Repr,
    scope: PhantomData<&'s ()>,
}

impl<'s> Local<'s> {
    const fn new(repr: Repr) -> Self {
        Local { repr, scope: PhantomData }
    }

    pub const fn undefined() -> Self {
        Local::new(Repr::Undefined)
    }
}

/// What a native function was called with. The values are the caller's registers.
#[derive(Clone, Copy)]
pub struct Args<'s> {
    window: u32,
    len: u32,
    construct: bool,
    rooted: std::marker::PhantomData<&'s ()>,
}

impl<'s> Args<'s> {
    pub(crate) fn new(window: usize, len: usize, construct: bool) -> Self {
        Args { window: window as u32, len: len as u32, construct, rooted: std::marker::PhantomData }
    }

    /// The function being called: where a bound function or a resolver keeps its state.
    pub fn callee(&self) -> Local<'s> {
        Local::new(Repr::Slot(self.window))
    }

    /// `this`. When constructing it is not meaningful.
    pub fn this(&self) -> Local<'s> {
        Local::new(Repr::Slot(self.window + 1))
    }

    /// `new.target` when called by `new`: it comes where a call has `this`.
    pub fn new_target(&self) -> Option<Local<'s>> {
        self.construct.then(|| Local::new(Repr::Slot(self.window + 1)))
    }

    /// Arguments passed, however many the function declares.
    pub fn len(&self) -> usize {
        self.len as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Argument `i`, or `undefined` past the last.
    pub fn get(&self, i: usize) -> Local<'s> {
        if i < self.len as usize {
            Local::new(Repr::Slot(self.window + 2 + i as u32))
        } else {
            Local::undefined()
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = Local<'s>> + '_ {
        (0..self.len()).map(|i| self.get(i))
    }
}

/// A script call that is active while a native function runs.
pub struct ScriptFrame<'s> {
    /// The function that was called, still rooted in its call window; `undefined` for a script.
    pub callee: Local<'s>,
    pub function: &'s sg_bytecode::Function,
    /// Where its code comes from.
    pub origin: &'s crate::ScriptOrigin,
    /// Whether it was called by `new`.
    pub construct: bool,
    /// Where in the source it is (1-based line and column).
    pub position: Option<sg_bytecode::Position>,
}

/// See [`Scope::named`].
pub struct Named<'v> {
    _entry: crate::interp::OriginGuard<'v>,
}

/// One of the calls under way, for [`Scope::stack_frames`].
pub enum StackFrame<'s> {
    Script(ScriptFrame<'s>),
    /// A native method that called what came before.
    Native(&'static str),
}

/// A property descriptor: the fields that are present.
#[derive(Clone, Copy, Default)]
pub struct Property<'s> {
    pub value: Option<Local<'s>>,
    pub getter: Option<Local<'s>>,
    pub setter: Option<Local<'s>>,
    pub writable: Option<bool>,
    pub enumerable: Option<bool>,
    pub configurable: Option<bool>,
}

/// Roots made through it live until it is dropped. Only the innermost open scope may make them.
pub struct Scope<'v, S: Store> {
    vm: &'v Vm<S>,
    base: usize,
    depth: u32,
}

impl<S: Store> Drop for Scope<'_, S> {
    fn drop(&mut self) {
        self.vm.store.set_top(self.base);
        self.vm.scopes.set(self.depth - 1);
    }
}

type R<T> = Result<T, Halt>;

impl<'v, S: Store> Scope<'v, S> {
    pub(crate) fn open(vm: &'v Vm<S>) -> Self {
        let depth = vm.scopes.get() + 1;
        vm.scopes.set(depth);
        Scope { vm, base: vm.store.top(), depth }
    }

    /// A scope inside this one, for a loop's body: its roots are released each time round.
    pub fn child(&self) -> Scope<'v, S> {
        Scope::open(self.vm)
    }

    pub fn vm(&self) -> &'v Vm<S> {
        self.vm
    }

    /// The store itself, for native code that only reads: a pass over values that allocates nothing need not root
    /// each one. The store's contract holds for the caller: a method that returns `Result<_, OutOfMemory>` may
    /// collect, and a value that is not in a register or a `Local` across such a call is lost.
    pub fn store(&self) -> &'v S {
        &self.vm.store
    }

    // ---- roots ----

    /// Roots a value just read from the heap or a register, before anything can move it.
    pub(crate) fn root(&self, value: S::V) -> R<Local<'_>> {
        assert_eq!(self.vm.scopes.get(), self.depth, "a scope inside this one is still open");
        let registers = self.store().registers();
        let top = self.store().top();
        if top >= registers.len() {
            return Err(Halt::Unsupported("the register stack is full"));
        }
        registers[top].set(value);
        self.store().set_top(top + 1);
        Ok(Local::new(Repr::Slot(top as u32)))
    }

    /// One of the realm's own objects (see [`intrinsic`]).
    pub fn at(&self, intrinsic: usize) -> Local<'_> {
        debug_assert!(intrinsic < intrinsic::FLOOR);
        Local::new(Repr::Slot(intrinsic as u32))
    }

    /// Keeps `value` in one of the realm's registers the library fills (`intrinsic::ARRAY_VALUES..MODULES`, and the two
    /// functions behind an error's `stack`), for the life of the realm: where the library holds an object it must
    /// find again without a property lookup.
    pub fn keep(&self, intrinsic: usize, value: Local) {
        let the_library_s =
            (intrinsic::ARRAY_VALUES..intrinsic::MODULES).contains(&intrinsic) || matches!(intrinsic, intrinsic::STACK_GETTER | intrinsic::STACK_SETTER);
        assert!(the_library_s, "not one of the library's registers");
        self.store().registers()[intrinsic].set(self.peek(value));
    }

    /// The register a local is, making one for a value that had none.
    pub(crate) fn cell(&self, local: Local) -> R<&'v Cell<S::V>> {
        let slot = match local.repr {
            Repr::Slot(slot) => slot,
            _ => match self.root(self.peek(local))?.repr {
                Repr::Slot(slot) => slot,
                _ => unreachable!("a root is a register"),
            },
        };
        Ok(&self.store().registers()[slot as usize])
    }

    /// The value now. One that points into the heap is stale after the next allocation.
    pub fn peek(&self, local: Local) -> S::V {
        match local.repr {
            Repr::Slot(slot) => self.store().registers()[slot as usize].get(),
            Repr::Undefined => S::V::undefined(),
            Repr::Null => S::V::null(),
            Repr::Bool(b) => S::V::bool(b),
            Repr::Int(i) => S::V::int32(i),
            Repr::Double(d) => S::V::number(d),
        }
    }

    /// Makes the register `to` hold what `from` holds. `to` must be a root of this scope's own making.
    pub fn assign(&self, to: Local, from: Local) {
        let Repr::Slot(slot) = to.repr else { panic!("not a register") };
        debug_assert!(slot as usize >= intrinsic::FLOOR);
        self.store().registers()[slot as usize].set(self.peek(from));
    }

    // ---- values ----

    pub fn undefined(&self) -> Local<'_> {
        Local::undefined()
    }

    pub fn null(&self) -> Local<'_> {
        Local::new(Repr::Null)
    }

    pub fn boolean(&self, b: bool) -> Local<'_> {
        Local::new(Repr::Bool(b))
    }

    pub fn int(&self, i: i32) -> Local<'_> {
        Local::new(Repr::Int(i))
    }

    pub fn number(&self, d: f64) -> Local<'_> {
        let i = d as i32;
        if f64::from(i) == d && !(i == 0 && d.is_sign_negative()) {
            Local::new(Repr::Int(i))
        } else {
            Local::new(Repr::Double(d))
        }
    }

    pub fn string(&self, s: &str) -> R<Local<'_>> {
        // A text has no more units than bytes.
        const SHORT: usize = 128;
        if s.len() > SHORT {
            return self.string_units(&utf16(s));
        }
        let (mut units, mut count) = ([0u16; SHORT], 0);
        for (to, unit) in units.iter_mut().zip(s.encode_utf16()) {
            *to = unit;
            count += 1;
        }
        self.string_units(&units[..count])
    }

    pub fn string_units(&self, units: &[u16]) -> R<Local<'_>> {
        let v = self.store().new_string(units).map_err(OutOfMemory::halt)?;
        self.root(v)
    }

    pub fn kind(&self, local: Local) -> Kind {
        self.peek(local).kind()
    }

    pub fn is_object(&self, local: Local) -> bool {
        self.peek(local).is_object()
    }

    pub fn is_undefined(&self, local: Local) -> bool {
        self.peek(local).is_undefined()
    }

    pub fn is_nullish(&self, local: Local) -> bool {
        self.peek(local).is_nullish()
    }

    pub fn is_callable(&self, local: Local) -> bool {
        self.store().callable(self.peek(local)).is_some()
    }

    pub fn is_string(&self, local: Local) -> bool {
        self.kind(local) == Kind::String
    }

    /// Whether both are the same value by bits: the same object, the same number form. Not `===`.
    pub fn same(&self, a: Local, b: Local) -> bool {
        self.peek(a).bits() == self.peek(b).bits()
    }

    /// A string's code units. Panics if it is not a string.
    pub fn units(&self, string: Local) -> Vec<u16> {
        self.store().with_string(self.peek(string), <[u16]>::to_vec)
    }

    /// A string as Rust has it, with U+FFFD for each lone surrogate. Panics if it is not a string.
    pub fn text(&self, string: Local) -> String {
        self.store().with_string(self.peek(string), |units| match units.iter().all(|&unit| unit < 0x80) {
            true => units.iter().map(|&unit| char::from(unit as u8)).collect(),
            false => String::from_utf16_lossy(units),
        })
    }

    /// The first `count` of them, or all. Panics if it is not a string.
    pub fn first_units(&self, string: Local, count: usize) -> Vec<u16> {
        self.store().with_string(self.peek(string), |units| units[..units.len().min(count)].to_vec())
    }

    pub fn class(&self, object: Local) -> Class {
        self.store().class(self.peek(object))
    }

    // ---- bigints ----

    /// A result of `sg_bigint` as a value, or as the error it is in Chrome. `Error::NotAnInteger` is the caller's to
    /// word.
    pub fn bigint(&self, result: Result<BigInt, Error>) -> R<Local<'_>> {
        let v = self.vm.new_bigint(result)?;
        self.root(v)
    }

    /// Runs `f` on a BigInt with the meter its work is charged to. `f` must allocate nothing in the store. Panics if it is
    /// not a BigInt.
    pub fn with_bigint<T>(&self, bigint: Local, f: impl FnOnce(Ref, &mut Meter) -> T) -> T {
        self.vm.with_bigint(self.peek(bigint), f)
    }

    /// What to return for an error of `sg_bigint`, as in [`Scope::bigint`].
    pub fn bigint_error(&self, error: Error) -> Halt {
        self.vm.bigint_error(error)
    }

    /// `StringToBigInt`: `None` for a text that is no BigInt.
    pub fn parse_bigint(&self, string: Local) -> R<Option<BigInt>> {
        self.vm.parse_bigint(self.peek(string))
    }

    // ---- keys ----

    /// The key for a name, interning it.
    pub fn key(&self, name: &str) -> R<Key> {
        let units = utf16(name);
        Key::of_units(&units, |u| self.store().intern(u)).map_err(OutOfMemory::halt)
    }

    /// A symbol that is the same as no other. `description` is a string or `undefined`.
    pub fn symbol(&self, description: Local) -> R<Local<'_>> {
        let v = self.store().new_symbol(self.cell(description)?).map_err(OutOfMemory::halt)?;
        self.root(v)
    }

    /// A host-private symbol hidden from key enumeration and Proxy traps. `description` is a string or `undefined`.
    pub fn private_symbol(&self, description: Local) -> R<Local<'_>> {
        let v = self.store().new_private_symbol(self.cell(description)?).map_err(OutOfMemory::halt)?;
        self.root(v)
    }

    /// The string a symbol was made with, or `undefined`.
    pub fn symbol_description(&self, symbol: Local) -> R<Local<'_>> {
        self.root(self.store().symbol_description(self.peek(symbol)))
    }

    /// `ToPropertyKey`.
    pub fn to_key(&self, value: Local) -> R<Key> {
        self.vm.to_key(self.cell(value)?)
    }

    /// The key as a value: a string, or the symbol.
    pub fn key_value(&self, key: Key) -> R<Local<'_>> {
        match key {
            Key::Name(atom) => self.root(self.store().atom(atom)),
            Key::Index(i) => self.string(&i.to_string()),
            Key::Symbol(_) => self.root(self.store().key_symbol(key)),
            // No list of keys has one.
            Key::Private(_) => Err(Halt::Unsupported("private name")),
        }
    }

    // ---- objects ----

    /// A new object whose prototype is `Object.prototype`.
    pub fn object(&self) -> R<Local<'_>> {
        self.object_with(self.at(intrinsic::OBJECT_PROTO), Class::Ordinary, 0)
    }

    /// A host collection with [[IsHTMLDDA]]. Its members come from the
    /// collection prototype, including length, so give it no function properties.
    pub fn html_dda(&self, call: NativeFn<S>) -> R<Local<'_>> {
        let n = self.vm.native(call, "", false, false);
        let proto = self.cell(self.at(intrinsic::OBJECT_PROTO))?;
        let v = self.store().new_native_as(n, proto, Class::HtmlDda, 0).map_err(OutOfMemory::halt)?;
        self.root(v)
    }

    /// A new object. `proto` is an object or `null`.
    pub fn object_with(&self, proto: Local, class: Class, slots: u8) -> R<Local<'_>> {
        if !S::TABLES && matches!(class, Class::Map | Class::Set) {
            return Err(Halt::Unsupported("a map or set on a store without tables"));
        }
        let v = self.store().new_object(self.cell(proto)?, class, slots).map_err(OutOfMemory::halt)?;
        self.root(v)
    }

    /// A new error whose prototype is `proto`: an object of the class of errors, with the `stack` every error has
    /// in V8 as its first own name. It has [`Class::ERROR_SLOTS`] slots of `undefined`, whose meaning is the library's.
    pub fn error_object(&self, proto: Local) -> R<Local<'_>> {
        let error = self.object_with(proto, Class::Error, Class::ERROR_SLOTS)?;
        self.define_accessor(error, crate::names::STACK, self.at(intrinsic::STACK_GETTER), self.at(intrinsic::STACK_SETTER), Attrs::CONFIGURABLE)?;
        Ok(error)
    }

    pub fn array(&self) -> R<Local<'_>> {
        self.object_with(self.at(intrinsic::ARRAY_PROTO), Class::Array, 0)
    }

    /// An array of these values.
    pub fn array_of(&self, values: &[Local]) -> R<Local<'_>> {
        let array = self.array()?;
        for (i, v) in values.iter().enumerate() {
            self.define(array, Key::Index(i as u32), *v, Attrs::DATA)?;
        }
        Ok(array)
    }

    pub fn slot(&self, object: Local, slot: u8) -> R<Local<'_>> {
        self.root(self.store().slot(self.peek(object), slot))
    }

    pub fn set_slot(&self, object: Local, slot: u8, value: Local) {
        self.store().set_slot(self.peek(object), slot, self.peek(value));
    }

    pub fn fresh(&self, value: Local) -> R<Local<'_>> { self.root(self.peek(value)) }
    pub fn unwrap_proxy(&self, value: Local) -> R<Local<'_>> { self.root(self.vm.unwrap_proxy_target(self.peek(value))) }
    pub fn take_refusal(&self) -> Option<crate::Refusal> { self.vm.around.refusal.take() }

    /// The prototype: an object or `null`.
    pub fn proto(&self, object: Local) -> R<Local<'_>> {
        self.root(self.vm.proto_of(self.peek(object))?)
    }

    /// `[[SetPrototypeOf]]`: `false` when the object refuses. `proto` is an object or `null`.
    pub fn set_proto(&self, object: Local, proto: Local) -> R<bool> {
        self.vm.around.refusal.set(None);
        self.vm.set_proto_obj(self.cell(object)?, self.cell(proto)?)
    }

    pub fn is_extensible(&self, object: Local) -> R<bool> {
        self.vm.is_extensible_obj(self.cell(object)?)
    }

    /// `[[PreventExtensions]]`.
    pub fn prevent_extensions(&self, object: Local) -> R<bool> {
        self.vm.around.refusal.set(None);
        self.vm.prevent_extensions_obj(self.cell(object)?)
    }

    /// An array's `length`. Panics if it is not an array.
    pub fn array_length(&self, array: Local) -> u32 {
        self.store().length(self.peek(array))
    }

    /// `[[Get]]`, on any value: a primitive's properties come from its prototype.
    pub fn get(&self, object: Local, key: Key) -> R<Local<'_>> {
        let v = self.vm.get(self.cell(object)?, key)?;
        self.root(v)
    }

    /// The value of an object's own element `index` with no property lookup, where the store lends it
    /// ([`Store::with_elements`]). `None` says nothing about the element: it is then asked for the general way.
    pub fn element(&self, object: Local, index: u32) -> R<Option<Local<'_>>> {
        let value = self.store().with_elements(self.peek(object), |row| row.get(index as usize).copied()).flatten();
        match value.filter(|v| v.kind() != Kind::Hole) {
            Some(value) => self.root(value).map(Some),
            None => Ok(None),
        }
    }

    /// `[[Get]]` of an object, with `receiver` as the `this` of a getter.
    pub fn get_as(&self, object: Local, key: Key, receiver: Local) -> R<Local<'_>> {
        let v = self.vm.get_from(self.peek(object), key, self.cell(receiver)?)?;
        self.root(v)
    }

    pub fn get_named(&self, object: Local, name: &str) -> R<Local<'_>> {
        self.get(object, self.key(name)?)
    }

    /// `Set(object, key, value, true)`: an assignment that throws when it cannot be made.
    pub fn set(&self, object: Local, key: Key, value: Local) -> R<()> {
        self.vm.assign(self.cell(object)?, key, self.cell(value)?, true)
    }

    /// `[[Set]]` of an object, for `receiver`: `false` when the assignment cannot be made.
    pub fn set_as(&self, object: Local, key: Key, value: Local, receiver: Local) -> R<bool> {
        self.vm.around.refusal.set(None);
        self.vm.set(self.cell(object)?, key, self.cell(value)?, self.cell(receiver)?)
    }

    /// `object[index] = value` where that is no more than the store of one plain element: `true` when it is done, and
    /// otherwise nothing has changed and [`Scope::set_as`] says what the assignment does. That one asks this first, so
    /// only a caller that wants to know which of the two it was has a use for it.
    pub fn put_element(&self, object: Local, index: u32, value: Local) -> R<bool> {
        self.vm.put_element(self.cell(object)?, index, self.cell(value)?)
    }

    /// Makes `key` an own data property with these attributes, replacing what was there. For objects the library
    /// builds: nothing is checked.
    pub fn define(&self, object: Local, key: Key, value: Local, attrs: Attrs) -> R<()> {
        self.store().define_data(self.cell(object)?, key, attrs, self.cell(value)?).map_err(OutOfMemory::halt)
    }

    /// Moves an own data property behind the object's other names, as if it had been defined last; its value and
    /// attributes stay. For setting a realm up, where some names are made before the ones a program lists first.
    pub fn move_last(&self, object: Local, key: Key) -> R<()> {
        let o = self.cell(object)?;
        let Some(own) = self.store().own(o.get(), key) else { return Ok(()) };
        assert!(!own.attrs.accessor(), "a data property");
        let value = self.root(own.value)?;
        self.store().remove(o.get(), key);
        self.store().define_data(o, key, own.attrs, self.cell(value)?).map_err(OutOfMemory::halt)
    }

    /// As `define`, for a getter and a setter; either may be `undefined`.
    pub fn define_accessor(&self, object: Local, key: Key, getter: Local, setter: Local, attrs: Attrs) -> R<()> {
        let attrs = attrs.with(Attrs::ACCESSOR).without(Attrs::WRITABLE);
        self.store().define_accessor(self.cell(object)?, key, attrs, self.cell(getter)?, self.cell(setter)?).map_err(OutOfMemory::halt)
    }

    /// `[[DefineOwnProperty]]`: `false` when the object refuses.
    pub fn define_own(&self, object: Local, key: Key, property: &Property) -> R<bool> {
        self.vm.around.refusal.set(None);
        let cell = |local: Option<Local>| local.map(|l| self.cell(l)).transpose();
        let desc = Descriptor {
            value: cell(property.value)?,
            getter: cell(property.getter)?,
            setter: cell(property.setter)?,
            writable: property.writable,
            enumerable: property.enumerable,
            configurable: property.configurable,
        };
        self.vm.define_own(self.cell(object)?, key, &desc)
    }

    /// `SameValue`. It can stop, because two BigInts may be long.
    pub fn same_value(&self, a: Local, b: Local) -> R<bool> {
        self.vm.same_value(self.peek(a), self.peek(b))
    }

    /// `IsStrictlyEqual`. It can stop, as [`Scope::same_value`] can.
    pub fn strict_equal(&self, a: Local, b: Local) -> R<bool> {
        self.vm.strict_equal(self.peek(a), self.peek(b))
    }

    /// [`Scope::strict_equal`], for a value of a row the store lends ([`Store::with_elements`]). It can stop too.
    pub fn strict_equal_to(&self, a: Local, b: S::V) -> R<bool> {
        self.vm.strict_equal(self.peek(a), b)
    }

    /// `CreateDataProperty`: `false` when the object refuses.
    pub fn create(&self, object: Local, key: Key, value: Local) -> R<bool> {
        self.vm.create_data(self.cell(object)?, key, self.cell(value)?)
    }

    /// `HasProperty`.
    pub fn has(&self, object: Local, key: Key) -> R<bool> {
        self.vm.has(self.peek(object), key)
    }

    pub fn has_own(&self, object: Local, key: Key) -> R<bool> {
        Ok(self.vm.own_property(self.cell(object)?, key)?.is_some())
    }

    /// `[[GetOwnProperty]]`: the attributes, the value or getter, and the setter.
    pub fn own(&self, object: Local, key: Key) -> R<Option<(Attrs, Local<'_>, Local<'_>)>> {
        let Some(p) = self.vm.own_property(self.cell(object)?, key)? else { return Ok(None) };
        // Both are read before either is rooted, and rooting does not allocate.
        Ok(Some((p.attrs, self.root(p.value)?, self.root(p.setter)?)))
    }

    /// `[[Delete]]`.
    pub fn delete(&self, object: Local, key: Key) -> R<bool> {
        self.vm.around.refusal.set(None);
        self.vm.delete(self.cell(object)?, key)
    }

    /// `[[OwnPropertyKeys]]`.
    pub fn own_keys(&self, object: Local) -> R<Vec<Key>> {
        self.vm.own_keys(self.cell(object)?)
    }

    // ---- the table of a map or set: see `Store` ----

    /// How many entries it has.
    pub fn table_len(&self, table: Local) -> u32 {
        self.store().table_len(self.peek(table))
    }

    /// Every key on its way to a table comes through here, to be charged for: a BigInt is a key by its value, which may
    /// be long.
    fn table_key<'k>(&self, key: Local<'k>) -> R<Local<'k>> {
        match self.kind(key) {
            Kind::BigInt => {
                self.charge(self.with_bigint(key, |x, _| x.units()))?;
                Ok(key)
            }
            _ => Ok(key),
        }
    }

    /// The value stored with a key.
    pub fn table_get(&self, table: Local, key: Local) -> R<Option<Local<'_>>> {
        let key = self.peek(self.table_key(key)?);
        self.store().table_get(self.peek(table), key).map(|value| self.root(value)).transpose()
    }

    pub fn table_has(&self, table: Local, key: Local) -> R<bool> {
        let key = self.peek(self.table_key(key)?);
        Ok(self.store().table_get(self.peek(table), key).is_some())
    }

    /// Stores `value` with `key`, in the entry that has the key or a new last one.
    pub fn table_put(&self, table: Local, key: Local, value: Local) -> R<Put> {
        self.store().table_put(self.cell(table)?, self.cell(self.table_key(key)?)?, self.cell(value)?).map_err(OutOfMemory::halt)
    }

    /// Deletes the entry with this key: whether there was one.
    pub fn table_remove(&self, table: Local, key: Local) -> R<bool> {
        Ok(self.store().table_remove(self.cell(table)?, self.cell(self.table_key(key)?)?))
    }

    pub fn table_clear(&self, table: Local) {
        self.store().table_clear(self.peek(table));
    }

    /// The next entry from the cursor on, as its key and value, and the cursor for the one after it.
    pub fn table_next(&self, table: Local, from: Cursor) -> R<Option<(Local<'_>, Local<'_>, Cursor)>> {
        let Some((key, value, after)) = self.store().table_next(self.peek(table), from) else { return Ok(None) };
        // Both are read before either is rooted, and rooting does not allocate.
        Ok(Some((self.root(key)?, self.root(value)?, after)))
    }

    // ---- bytes: see `Store`. What makes or moves them can take a whole collection, also when it is refused, so each
    // time the interrupt word is looked at ----

    /// `None` when there is no memory for them.
    pub fn new_bytes(&self, length: u64, maximum: Option<u64>) -> R<Option<Local<'_>>> {
        self.charge(FUEL)?;
        self.store().new_bytes(length, maximum).ok().map(|bytes| self.root(bytes)).transpose()
    }

    pub fn bytes_info(&self, bytes: Local) -> BytesInfo {
        self.store().bytes_info(self.peek(bytes))
    }

    pub fn is_bytes_transferable(&self, bytes: Local) -> bool {
        self.store().is_bytes_transferable(self.peek(bytes))
    }

    /// Roots a live `S::V` produced by a store helper or `Vm::run` into this scope.
    pub fn root_value(&self, value: S::V) -> R<Local<'_>> {
        self.root(value)
    }

    /// Whether they have this length now: not when there is no memory, nor when they cannot be that long.
    pub fn set_bytes_length(&self, bytes: Local, length: u64) -> R<bool> {
        self.charge(FUEL)?;
        Ok(self.store().set_bytes_length(self.cell(bytes)?, length).unwrap_or(false))
    }

    /// Moves them to new ones. `None`, and nothing changed, when there is no memory, or they are detached.
    pub fn transfer_bytes(&self, bytes: Local, length: u64, maximum: Option<u64>) -> R<Option<Local<'_>>> {
        self.charge(FUEL)?;
        let new = self.store().transfer_bytes(self.cell(bytes)?, length, maximum);
        new.ok().flatten().map(|bytes| self.root(bytes)).transpose()
    }

    pub fn copy_bytes(&self, from: (Local, u64), to: (Local, u64), count: u64) -> bool {
        self.store().copy_bytes((self.peek(from.0), from.1), (self.peek(to.0), to.1), count)
    }

    // ---- typed arrays: see `typed` ----

    /// Where the elements of a typed array are now. `None` if its buffer is detached, or too short now for the array.
    pub fn view(&self, array: Local) -> Option<View> {
        let array = self.peek(array);
        self.vm.typed_view(array, self.store().class(array).element_size()?)
    }

    /// Element `i` of a numeric typed array as a number, if there is one: nothing of the program runs.
    pub fn number_at(&self, array: Local, i: u32) -> Option<f64> {
        let array = self.peek(array);
        let element = self.vm.load_element(array, self.store().class(array), i).ok().flatten()?;
        element.as_int32().map(f64::from).or_else(|| element.as_f64())
    }

    /// Stores `d` as element `i` of a typed array, if there is one: nothing of the program runs.
    pub fn put_number(&self, array: Local, i: u32, d: f64) {
        let array = self.peek(array);
        self.vm.save_element(array, self.store().class(array), i, d);
    }

    /// As [`Scope::view`], for a `DataView`: its elements are its bytes.
    pub fn data_view(&self, view: Local) -> Option<View> {
        self.vm.typed_view(self.peek(view), 1)
    }

    /// The number that the bytes from `at` on are, as an element of a typed array of `class`; `little` says that the
    /// lowest byte is first. `None` if they are not all there.
    pub fn read_as(&self, class: Class, bytes: Local, at: u64, little: bool) -> R<Option<Local<'_>>> {
        self.vm.read_as(class, self.peek(bytes), at, little)?.map(|value| self.root(value)).transpose()
    }

    /// Stores `d` as [`Scope::read_as`] reads it. `false`, and nothing is stored, if not all of its bytes are there.
    pub fn write_as(&self, class: Class, bytes: Local, at: u64, d: f64, little: bool) -> bool {
        self.vm.write_as(class, self.peek(bytes), at, d, little)
    }

    /// Whether `object` is a typed array and `key` stands for one of its elements, there or not.
    pub fn is_element_key(&self, object: Local, key: Key) -> bool {
        self.is_object(object) && self.vm.is_element_key(self.class(object), key)
    }

    // ---- functions ----

    /// A function in native code, not a constructor.
    pub fn function(&self, name: &str, length: u32, function: NativeFn<S>) -> R<Local<'_>> {
        self.function_with(name, length, function, false, self.at(intrinsic::FUNCTION_PROTO))
    }

    /// A function in native code that `new` may call.
    pub fn constructor(&self, name: &str, length: u32, function: NativeFn<S>) -> R<Local<'_>> {
        self.function_with(name, length, function, true, self.at(intrinsic::FUNCTION_PROTO))
    }

    /// A function in native code that keeps state: `slots` values of its own, read with [`Scope::slot`] from
    /// [`Args::callee`]. A bound function and a promise's resolvers are made this way.
    pub fn closure(&self, name: &str, length: u32, function: NativeFn<S>, constructor: bool, slots: u8) -> R<Local<'_>> {
        self.function_made(name, length, function, constructor, self.at(intrinsic::FUNCTION_PROTO), slots, false)
    }

    /// As [`Scope::closure`], for a function that stands for the one in its slot 0, as a bound function does:
    /// `instanceof` asks that one. The caller fills slot 0 before the function can be reached.
    pub fn standing_for(&self, target: Local, function: NativeFn<S>, constructor: bool, slots: u8) -> R<Local<'_>> {
        debug_assert!(slots > 0 && self.is_callable(target));
        let f = self.function_made("", 0, function, constructor, self.at(intrinsic::FUNCTION_PROTO), slots, true)?;
        self.set_slot(f, 0, target);
        Ok(f)
    }

    /// Returns the `[[BoundTargetFunction]]` if `value` is a bound function created with [`Scope::standing_for`].
    pub fn stands_for(&self, value: Local) -> Option<Local<'_>> {
        let target = self.vm.stands_for(self.peek(value))?;
        self.root(target).ok()
    }

    /// Whether `value` is a function in native code.
    pub fn is_native(&self, value: Local) -> bool {
        matches!(self.store().callable(self.peek(value)), Some(crate::store::Callable::Native { .. }))
    }

    /// The name a function in native code was made with: what its text shows, whatever its `name` holds now. `None`
    /// for a program's function.
    pub fn native_name(&self, value: Local) -> Option<String> {
        self.vm.native_name(self.peek(value))
    }

    /// Borrow the definition directly from the loaded script, without consulting JS properties.
    pub fn function_source(&self, value: Local) -> Option<&str> {
        let Callable::Script { code, .. } = self.store().callable(self.peek(value))? else { return None };
        let (text, start, end) = self.vm.loaded(code).f.source.as_ref()?;
        text.get(*start as usize..*end as usize)
    }

    /// Shows `each` the calls under way, the innermost first, until it says `false`: the script calls, and the native
    /// methods between them that have a name. It ends where the host began. `each` must not enter or leave
    /// a frame, so it runs no code of the page and calls nothing native: the lists of calls are borrowed meanwhile.
    pub fn stack_frames<'s>(&'s self, mut each: impl FnMut(StackFrame<'s>) -> bool) {
        self.vm.origin.walk(self.vm, |step| {
            !each(match step {
                crate::interp::Step::Method(name) => StackFrame::Native(name),
                crate::interp::Step::Script(site) => {
                    let at = self.vm.loaded(site.id);
                    StackFrame::Script(ScriptFrame {
                        callee: Local::new(Repr::Slot(site.base)),
                        function: &at.f,
                        origin: &at.origin,
                        construct: site.construct,
                        position: at.f.position(site.pc as usize),
                    })
                }
            })
        });
    }

    /// Whether `value` is a non-strict ordinary script function (which permits legacy `.caller`/`.arguments`).
    pub fn is_sloppy_function(&self, value: Local) -> bool {
        let Some(Callable::Script { code, .. }) = self.store().callable(self.peek(value)) else { return false };
        // The embedder's own function is as a built-in here: its caller and arguments are not the program's to read.
        if self.vm.is_private_code(code) {
            return false;
        }
        let flags = self.vm.loaded(code).f.flags;
        !flags.strict && !flags.arrow && !flags.method && !flags.class && !flags.generator && !flags.async_fn
    }

    /// Returns the immediate non-strict JS caller function of the innermost active activation of `target`, if any.
    pub fn active_caller<'s>(&'s self, target: Local<'s>) -> Option<Local<'s>> {
        let (_, caller) = self.vm.origin.find_active(self.store(), self.peek(target).bits())?;
        let caller = caller?;
        if caller.code == crate::interp::ActiveCall::NATIVE {
            return None;
        }
        // A caller that is the embedder's own code is no caller, as a built-in is none.
        if self.vm.is_private_code(caller.code) {
            return None;
        }
        let loaded = self.vm.loaded(caller.code);
        if loaded.f.flags.strict {
            return None;
        }
        if self.store().registers()[caller.base as usize].get().is_undefined() {
            return None;
        }
        Some(Local::new(Repr::Slot(caller.base)))
    }

    /// Returns `(base, function, argc)` for the innermost active activation of `target`, if any.
    pub fn active_arguments(&self, target: Local) -> Option<(u32, std::rc::Rc<sg_bytecode::Function>, u32)> {
        let (call, _) = self.vm.origin.find_active(self.store(), self.peek(target).bits())?;
        let loaded = self.vm.loaded(call.code);
        Some((call.base, loaded.f.clone(), call.argc()))
    }

    /// A rooted register slot inside an active call window.
    pub fn register_slot(&self, slot: u32) -> Local<'_> {
        Local::new(Repr::Slot(slot))
    }

    /// The name a function was made with, a string, found without running any of the program's code or reading `name`:
    /// - a program's function: the one the source gives it, also by what an anonymous function is the value of;
    /// - one in native code: the one it was installed under;
    /// - a bound function: `bound ` and its target's, which can be none.
    ///
    /// A function whose key is a number stops the program: `5` names it and `[5]` does not, and the parser gives both as
    /// one. `None` for no function, and for one without such a name: with a computed key, only `name` has it. Where
    /// Chrome's messages call an object `#<Name>` this is its constructor's name, and an object whose constructor has
    /// none is called as one without a constructor. (The message of `JSON.stringify` on a cycle has rules of its own.)
    pub fn made_name(&self, function: Local) -> R<Option<Local<'_>>> {
        let (store, mut at, mut bound) = (self.store(), self.peek(function), 0);
        // Nothing here allocates, so `at` stays good.
        while let Some(target) = self.vm.stands_for(at) {
            self.vm.charge(1)?;
            at = target;
            bound += 1;
        }
        let name = match store.callable(at) {
            None => return Ok(None),
            Some(Callable::Script { code, .. }) => {
                let loaded = self.vm.loaded(code);
                if loaded.f.flags.number_key {
                    return Err(Halt::Unsupported("the name of a function whose key is a number"));
                }
                let name = store.atom(loaded.name);
                if bound == 0 {
                    return Ok(if store.with_string(name, <[u16]>::is_empty) { None } else { Some(self.root(name)?) });
                }
                store.with_string(name, <[u16]>::to_vec)
            }
            Some(Callable::Native { .. }) => utf16(&self.vm.native_name(at).unwrap_or_default()),
        };
        if bound == 0 && name.is_empty() {
            return Ok(None);
        }
        self.string_units(&[utf16("bound ").repeat(bound), name].concat()).map(Some)
    }

    /// `IsConstructor`.
    pub fn is_constructor(&self, value: Local) -> bool {
        self.vm.is_constructor(self.peek(value))
    }

    pub(crate) fn function_with(&self, name: &str, length: u32, function: NativeFn<S>, constructor: bool, proto: Local) -> R<Local<'_>> {
        self.function_made(name, length, function, constructor, proto, 0, false)
    }

    #[allow(clippy::too_many_arguments)]
    fn function_made(&self, name: &str, length: u32, function: NativeFn<S>, constructor: bool, proto: Local, slots: u8, stands_for: bool) -> R<Local<'_>> {
        let n = self.vm.native(function, name, constructor, stands_for);
        let v = self.store().new_native(n, self.cell(proto)?, slots).map_err(OutOfMemory::halt)?;
        let f = self.root(v)?;
        self.define(f, crate::store::names::LENGTH, self.number(length.into()), Attrs::CONFIGURABLE)?;
        self.define(f, crate::store::names::NAME, self.string(name)?, Attrs::CONFIGURABLE)?;
        Ok(f)
    }

    /// Defines a method as built-in ones are: writable and configurable, not enumerable.
    pub fn method(&self, object: Local, name: &str, length: u32, function: NativeFn<S>) -> R<()> {
        let scope = self.child();
        let f = scope.function(name, length, function)?;
        scope.define(object, scope.key(name)?, f, Attrs::HIDDEN)
    }

    /// `Function.prototype[@@hasInstance]`. A realm has one, and `instanceof` knows it from any other method.
    pub fn has_instance_function(&self) -> R<Local<'_>> {
        fn has_instance<'s, S: Store>(cx: &'s Scope<'_, S>, args: Args<'s>) -> R<Local<'s>> {
            Ok(cx.boolean(cx.ordinary_has_instance(args.this(), args.get(0))?))
        }
        let f = self.function("[Symbol.hasInstance]", 1, has_instance::<S>)?;
        if let Some(crate::store::Callable::Native { code: n, .. }) = self.store().callable(self.peek(f)) {
            self.vm.has_instance.set(n);
        }
        Ok(f)
    }

    /// `OrdinaryHasInstance(constructor, value)`.
    pub fn ordinary_has_instance(&self, constructor: Local, value: Local) -> R<bool> {
        self.vm.ordinary_has_instance(self.cell(constructor)?, self.cell(value)?)
    }

    /// Records the native function ID of `Function.prototype.call` so `dispatch_window` can invoke it in-place.
    pub fn register_function_call(&self, f: Local) {
        if let Some(Callable::Native { code: n, .. }) = self.store().callable(self.peek(f)) {
            self.vm.fn_call.set(n);
        }
    }

    /// `Call(function, this, args)` forwarding arguments `args[start..]` directly from the caller's register window.
    pub fn call_args_tail(&self, function: Local, this: Local, args: &Args, start: usize) -> R<Local<'_>> {
        assert_eq!(self.vm.scopes.get(), self.depth, "a scope inside this one is still open");
        let count = args.len().saturating_sub(start);
        let registers = self.store().registers();
        let base = self.store().top();
        if base + 2 + count + 4 * RESERVE > registers.len() {
            return Err(self.vm.error(ErrorKind::Range, "Maximum call stack size exceeded"));
        }
        registers[base].set(self.peek(function));
        registers[base + 1].set(self.peek(this));
        let src = args.window as usize + 2 + start;
        for i in 0..count {
            registers[base + 2 + i].set(registers[src + i].get());
        }
        self.store().set_top(base + 2 + count);
        match self.vm.call_window_from(base, count, false, Bridge::Unknown) {
            Ok(v) => {
                registers[base].set(v);
                self.store().set_top(base + 1);
                Ok(Local::new(Repr::Slot(base as u32)))
            }
            Err(halt) => {
                self.store().set_top(base);
                Err(halt)
            }
        }
    }

    /// Fast `Call(function, this, array)` when `array` is a hole-free dense `Class::Array` or unmapped
    /// `Class::Arguments` within argument limits.
    /// Returns `None` otherwise (caller falls back to `CreateListFromArrayLike`).
    pub fn try_call_dense_array(&self, function: Local, this: Local, array: Local) -> Option<R<Local<'_>>> {
        let arr_val = self.peek(array);
        if !arr_val.is_object() {
            return None;
        }
        let class = self.store().class(arr_val);
        let len = match class {
            Class::Array => self.store().length(arr_val) as usize,
            Class::Arguments => {
                // Only unmapped arguments (slot 1 is `undefined`) read straight from dense elements.
                if !self.store().slot(arr_val, 1).is_undefined() {
                    return None;
                }
                let own_len = self.store().own(arr_val, crate::names::LENGTH)?;
                if own_len.attrs.accessor() {
                    return None;
                }
                let n = own_len.value.as_int32()?;
                if n < 0 {
                    return None;
                }
                n as usize
            }
            _ => return None,
        };
        if len > 65_535 {
            return None;
        }
        if len == 0 {
            return Some(self.call(function, this, &[]));
        }
        assert_eq!(self.vm.scopes.get(), self.depth, "a scope inside this one is still open");
        let registers = self.store().registers();
        let base = self.store().top();
        if base + 2 + len + 4 * RESERVE > registers.len() {
            return Some(Err(self.vm.error(ErrorKind::Range, "Maximum call stack size exceeded")));
        }
        let copy_slice = |elems: &[S::V]| {
            if elems.len() < len {
                return false;
            }
            for (i, &v) in elems[..len].iter().enumerate() {
                if v.kind() == Kind::Hole {
                    return false;
                }
                registers[base + 2 + i].set(v);
            }
            true
        };
        let copied = if class == Class::Arguments {
            self.store().with_dense_arguments(arr_val, copy_slice)
        } else {
            self.store().with_elements(arr_val, copy_slice)
        };
        if copied != Some(true) {
            return None;
        }
        if let Err(halt) = self.vm.charge(len as u32) {
            return Some(Err(halt));
        }
        registers[base].set(self.peek(function));
        registers[base + 1].set(self.peek(this));
        self.store().set_top(base + 2 + len);
        Some(match self.vm.call_window_from(base, len, false, Bridge::Unknown) {
            Ok(v) => {
                registers[base].set(v);
                self.store().set_top(base + 1);
                Ok(Local::new(Repr::Slot(base as u32)))
            }
            Err(halt) => {
                self.store().set_top(base);
                Err(halt)
            }
        })
    }

    /// `Call(function, this, args)`.
    pub fn call(&self, function: Local, this: Local, args: &[Local]) -> R<Local<'_>> {
        self.invoke(function, this, args, false)
    }

    /// `Construct(function, args, target)`.
    pub fn construct_as(&self, function: Local, target: Local, args: &[Local]) -> R<Local<'_>> {
        self.invoke(function, target, args, true)
    }

    /// `Construct(function, args)`, with the function as `new.target`.
    pub fn construct(&self, function: Local, args: &[Local]) -> R<Local<'_>> {
        self.invoke(function, function, args, true)
    }

    /// As long as it lives, a stack has a line for the native method that runs: `method`.
    pub fn named(&self, method: &'static str) -> Named<'v> {
        Named { _entry: self.vm.origin.enter_method(method) }
    }

    /// `Call(function, this, args)` by a native method that is [named](Scope::named).
    pub fn callback(&self, function: Local, this: Local, args: &[Local]) -> R<Local<'_>> {
        self.invoke_from(function, this, args, false, Bridge::Method)
    }

    fn invoke(&self, function: Local, this: Local, args: &[Local], construct: bool) -> R<Local<'_>> {
        self.invoke_from(function, this, args, construct, Bridge::Unknown)
    }

    fn invoke_from(&self, function: Local, this: Local, args: &[Local], construct: bool, bridge: Bridge) -> R<Local<'_>> {
        assert_eq!(self.vm.scopes.get(), self.depth, "a scope inside this one is still open");
        let registers = self.store().registers();
        let base = self.store().top();
        if base + 2 + args.len() + 4 * RESERVE > registers.len() {
            return Err(self.vm.error(ErrorKind::Range, "Maximum call stack size exceeded"));
        }
        registers[base].set(self.peek(function));
        registers[base + 1].set(self.peek(this));
        for (i, a) in args.iter().enumerate() {
            registers[base + 2 + i].set(self.peek(*a));
        }
        self.store().set_top(base + 2 + args.len());
        match self.vm.call_window_from(base, args.len(), construct, bridge) {
            Ok(v) => {
                registers[base].set(v);
                self.store().set_top(base + 1);
                Ok(Local::new(Repr::Slot(base as u32)))
            }
            Err(halt) => {
                self.store().set_top(base);
                Err(halt)
            }
        }
    }

    /// Spends `units` of the budget between looks at the interrupt word: a native loop calls this as it goes, so that
    /// the browser can stop it.
    pub fn charge(&self, units: u32) -> R<()> {
        self.vm.charge(units)
    }

    // ---- the world around ----

    /// Whole milliseconds since 1970 began in UTC, by the host's clock.
    pub fn now(&self) -> R<f64> {
        self.vm.around.now()
    }

    /// Standalone runtimes use the built-in rejection tracker by default.
    pub fn tracks_rejections(&self) -> bool {
        self.vm.around.host.as_ref().is_none_or(|host| host.tracks_rejections())
    }

    pub fn active_realm_id(&self) -> u16 {
        self.store().active_realm() as u16
    }

    pub fn current_origin(&self) -> Option<crate::ScriptOrigin> {
        self.vm.current_origin()
    }

    pub fn current_page_site(&self) -> Option<crate::ThrowSite> {
        self.vm.current_page_site()
    }

    pub fn last_throw_site(&self) -> Option<crate::ThrowSite> {
        self.vm.last_throw_site()
    }

    pub fn take_throw_site(&self) -> Option<crate::ThrowSite> {
        self.vm.take_throw_site()
    }

    pub fn set_throw_site(&self, site: Option<crate::ThrowSite>) {
        self.vm.set_throw_site(site);
    }

    pub fn with_origin<T>(&self, origin: crate::ScriptOrigin, f: impl FnOnce() -> T) -> T {
        let _guard = self.vm.origin.enter_origin(origin);
        f()
    }

    /// The host's locale, if it has one.
    pub fn locale(&self) -> Option<&str> {
        self.vm.around.host.as_ref()?.locale()
    }

    /// The host's default IANA time zone identifier, if it has one.
    pub fn time_zone_id(&self) -> Option<&str> {
        self.vm.around.host.as_ref()?.time_zone_id()
    }

    /// The order of two texts in `locale`, where something was given that knows it ([`crate::Vm::set_collate`]).
    pub fn collate(&self, locale: &str, a: &[u16], b: &[u16]) -> Option<std::cmp::Ordering> {
        self.vm.around.collate.get()?(locale, a, b)
    }

    /// End offsets as pairs of UTF-16 units, with word status in the high bit.
    pub fn segment(&self, locale: &str, kind: &str, text: &[u16]) -> Option<Vec<u16>> {
        self.vm.around.segment.get()?(locale, kind, text)
    }

    pub fn sort_compare(&self, options: crate::Collation, a: &[u16], b: &[u16]) -> Option<std::cmp::Ordering> {
        self.vm.around.sort_compare.get()?(options, a, b)
    }

    /// A language tag in one of its forms, where something was given that knows them ([`crate::Vm::set_retag`]).
    pub fn retag(&self, form: TagForm, tag: &str) -> Option<String> {
        self.vm.around.retag.get()?(form, tag)
    }

    /// Normalizes UTF-16 code units into `NFC`/`NFD`/`NFKC`/`NFKD` ([`crate::Vm::set_normalize`]).
    pub fn normalize(&self, form: &str, units: &[u16]) -> Option<Vec<u16>> {
        self.vm.around.normalize.get()?(form, units)
    }

    /// Hands `read` the local time zone at `at`, a time on `side`'s clock.
    pub fn zone<T>(&self, at: i64, side: Side, read: impl FnOnce(&Zone) -> T) -> R<T> {
        self.vm.around.zone(at, side, read)
    }

    /// Tells the host of a message of `console`.
    pub fn console(&self, method: &str, text: &[u16]) {
        self.vm.around.console(method, text);
    }

    // ---- conversions ----

    pub fn to_boolean(&self, value: Local) -> bool {
        crate::interp::truthy(self.store(), self.peek(value))
    }

    /// `ToNumber`.
    pub fn to_number(&self, value: Local) -> R<f64> {
        match crate::interp::primitive_number(self.store(), self.peek(value)) {
            Some(d) => Ok(d),
            None => self.vm.to_number(self.cell(value)?),
        }
    }

    /// `ToNumeric`: a number, or a BigInt as it is.
    pub fn to_numeric(&self, value: Local) -> R<Local<'_>> {
        let v = self.vm.numeric(self.peek(value))?;
        self.root(v)
    }

    /// `ToIntegerOrInfinity`.
    pub fn to_integer(&self, value: Local) -> R<f64> {
        let d = self.to_number(value)?;
        Ok(if d.is_nan() { 0.0 } else { d.trunc() + 0.0 })
    }

    pub fn to_int32(&self, value: Local) -> R<i32> {
        Ok(crate::convert::to_int32(self.to_number(value)?))
    }

    pub fn to_uint32(&self, value: Local) -> R<u32> {
        Ok(self.to_int32(value)? as u32)
    }

    /// `ToLength`.
    pub fn to_length(&self, value: Local) -> R<u64> {
        let d = self.to_integer(value)?;
        Ok(if d <= 0.0 { 0 } else { d.min(9_007_199_254_740_991.0) as u64 })
    }

    /// `ToString`, as a string value.
    pub fn to_string<'s>(&'s self, value: Local<'s>) -> R<Local<'s>> {
        if self.is_string(value) {
            return Ok(value);
        }
        let v = self.vm.to_string(self.cell(value)?)?;
        self.root(v)
    }

    /// `ToString`, as code units.
    pub fn to_units(&self, value: Local) -> R<Vec<u16>> {
        match crate::interp::primitive_units(self.store(), self.peek(value)) {
            Some(units) => Ok(units),
            None => self.vm.to_units(self.cell(value)?),
        }
    }

    pub fn to_object<'s>(&'s self, value: Local<'s>) -> R<Local<'s>> {
        if self.is_object(value) {
            return Ok(value);
        }
        let v = self.vm.to_object(self.cell(value)?)?;
        self.root(v)
    }

    pub fn to_primitive<'s>(&'s self, value: Local<'s>, hint: Hint) -> R<Local<'s>> {
        if !self.is_object(value) {
            return Ok(value);
        }
        let v = self.vm.to_primitive(self.cell(value)?, hint)?;
        self.root(v)
    }

    /// `typeof`.
    pub fn type_of(&self, value: Local) -> &'static str {
        crate::interp::type_of(self.store(), self.peek(value))
    }

    // ---- errors ----

    /// Throws `value`: returns what the native function must return.
    pub fn throw(&self, value: Local) -> Halt {
        self.store().set_pending(self.peek(value));
        Halt::Throw
    }

    /// Throws a new error of `kind`.
    pub fn error(&self, kind: ErrorKind, message: &str) -> Halt {
        self.vm.error(kind, message)
    }

    pub fn type_error(&self, message: &str) -> Halt {
        self.vm.error(ErrorKind::Type, message)
    }

    pub fn range_error(&self, message: &str) -> Halt {
        self.vm.error(ErrorKind::Range, message)
    }

    /// The exception a call just failed with (`Err(Halt::Throw)`), taken so that the native code can go on.
    pub fn caught(&self) -> R<Local<'_>> {
        self.root(self.store().take_pending())
    }
}
