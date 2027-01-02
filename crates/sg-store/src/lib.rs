//! [`HeapStore`]: the interpreter's [`Store`] on `sg-heap` and `sg-object`. `sg_vm::model::Model` stays as the
//! stand-in the two are compared with.
//!
//! Every object is an `sg_object` object with [`FIXED`] slots of the store's own after its properties (the
//! prototype and what a function or an array carries), then its internal slots. Strings and BigInts are data
//! objects and environments are plain slot objects, as are symbols (a description and a number). Each method opens
//! the outermost scope and closes it before it returns.
//!
//! A map or set has its table (`sg_object::table`) beside its other slots. The low half of a string's or
//! BigInt's first word tells its length, and the high half is its hash, 0 until it is asked for.
//!
//! Not built yet: the prototype is a slot and not part of the shape. Dead shapes, unreferenced dynamic atoms, and
//! collected dynamic symbols are reclaimed at safe points (`collect` and `end_of_turn`).
#![forbid(unsafe_code)]

use sg_heap::{Config, Counters, Heap, Local, RootSource, Scope, BIGINT, STRING, SYMBOL};
pub use sg_heap::{BorrowedGuard, BorrowedSpan};
use sg_object::{object, table, Attributes, PropertyKey, Root, Seed, ShapeTable};
use sg_value::Value;
use sg_vm::{
    intrinsic, is_agent_register, names, Attrs, BytesInfo, Callable, Class, Cursor, Key, Kind, Listed, OutOfMemory,
    Own, PropIc, Put, Room, ShapeNow, Store, Word, MOST_BYTES,
};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::rc::Rc;

mod buffer_source;
mod ic;
mod listing;
mod metadata;
mod weak;
pub use weak::CollectHandle;

pub(crate) const WELL_KNOWN_SYMBOLS: usize = Key::WELL_KNOWN.len();

const ENV_KIND: u16 = object::FIRST_FREE_KIND;
// Pinned for `sg-jit`'s inline `LoadEnv`/`StoreEnv` and `ToBoolean` AArch64 fast paths.
const _: () = assert!(
    object::OBJECT_KIND == 1
        && ENV_KIND == 9
        && Class::ALL.len() <= 128
        && Class::HtmlDda as u8 == 47
        && object::CLASS_AT == 33
);
const BYTES_KIND: u16 = object::FIRST_FREE_KIND + 1;
const WEAK_TABLE_KIND: u16 = object::FIRST_FREE_KIND + 2;
const WEAK_CELL_KIND: u16 = object::FIRST_FREE_KIND + 3;
const EPHEMERON_KIND: u16 = object::FIRST_FREE_KIND + 4;
const FINALIZER_KIND: u16 = object::FIRST_FREE_KIND + 5;
const STRING_KIND: u16 = STRING | 1;
pub(crate) const SYMBOL_KIND: u16 = SYMBOL | 1;
/// The low half of word 0 is twice the number of limbs, plus 1 for a negative value; the limbs follow.
const BIGINT_KIND: u16 = BIGINT | 1;

// A symbol's slots.
pub(crate) const DESCRIPTION: u32 = 0;
pub(crate) const NUMBER: u32 = 1;

/// Properties kept in the object itself.
pub(crate) const INLINE: u8 = 4;

// The store's slots in every object.
pub(crate) const PROTO: u32 = 0;
/// What [`Callable`] the object is, as an int32 below; `undefined` when it cannot be called.
pub(crate) const TAG: u32 = 1;
/// A function's code number; an array's `length`; a map's or set's table, `undefined` while it has none.
pub(crate) const A: u32 = 2;
/// A script function's environment; whether an array's `length` can be written (`undefined` until it cannot); the
/// number of a map's or set's next entry.
pub(crate) const B: u32 = 3;
/// An arrow function's `this`.
pub(crate) const C: u32 = 4;
pub(crate) const FIXED: u32 = 5;
// Both normal and host objects have INLINE properties, then overflow and elements.
pub(crate) const EXTRA: u32 = INLINE as u32 + 2;
const _: () = assert!(A == TAG + 1 && SCRIPT_WITH_THIS == SCRIPT + 1);

pub(crate) const SCRIPT: i32 = 1;
pub(crate) const SCRIPT_WITH_THIS: i32 = 2;
const NATIVE: i32 = 3;
const TAG_MASK: i32 = 3;

pub(crate) fn pack_tag(tag: i32, realm: u32) -> i32 {
    debug_assert!(tag & !TAG_MASK == 0);
    let shifted = i32::try_from(realm).expect("fewer than 2^29 realms").checked_shl(2).expect("fewer than 2^29 realms");
    shifted | tag
}

pub(crate) struct RealmData {
    pub(crate) regs: [Value; intrinsic::FLOOR],
    pub(crate) globals: Vec<Global>,
    pub(crate) young_globals: Vec<u32>,
    pub(crate) young_regs: bool,
}

impl Default for RealmData {
    fn default() -> Self {
        RealmData {
            regs: [Value::undefined(); intrinsic::FLOOR],
            globals: Vec::new(),
            young_globals: Vec::new(),
            young_regs: false,
        }
    }
}

/// A named property of the global object (plus optional top-level classic-script lexical binding for the same name).
pub(crate) struct Global {
    pub(crate) atom: u32,
    pub(crate) present: bool,
    pub(crate) attrs: Attrs,
    pub(crate) value: Value,
    pub(crate) setter: Value,
    /// When it was last added: the order `own_keys` gives.
    pub(crate) stamp: u64,
    /// Global lexical state: `0` = none, `1` = `let`/`class`, `2` = `const`.
    pub(crate) lex_state: u8,
    /// Global lexical value (`Value::hole()` while in TDZ).
    pub(crate) lex_value: Value,
}

/// What the store keeps outside the heap that a collection must see.
pub(crate) struct Roots {
    pub(crate) registers: Box<[Cell<Value>]>,
    pub(crate) top: Cell<usize>,
    pub(crate) pending: Cell<Value>,
    pub(crate) atoms: RefCell<Vec<Value>>,
    /// Well-known symbols (`0..WELL_KNOWN_SYMBOLS`) as direct values, and dynamic symbols (`>= WELL_KNOWN_SYMBOLS`)
    /// as weak cells (`WEAK_CELL_KIND`) or `Value::undefined()` when freed for reuse.
    pub(crate) symbols: RefCell<Vec<Value>>,
    /// Strong roots for dynamic symbols referenced as property keys in live shapes.
    pub(crate) shape_symbols: RefCell<Vec<Value>>,
    /// Strong roots for dynamic symbols handed out as `Key::Symbol` during the current turn.
    pub(crate) turn_symbols: RefCell<Vec<Value>>,
    /// The active realm's globals, swapped in O(1) on realm switch so `global_get`/`global_put` stay a single index.
    pub(crate) globals: RefCell<Vec<Global>>,
    pub(crate) realms: RefCell<Vec<Option<Box<RealmData>>>>,
    pub(crate) active_realm: Cell<u32>,
    pub(crate) global_atoms: RefCell<Vec<u32>>,
    pub(crate) pins: RefCell<Vec<Option<Value>>>,
    pub(crate) free_pins: RefCell<Vec<u32>>,
    pub(crate) kept_objects: RefCell<Vec<Value>>,
    pub(crate) pending_cleanups: RefCell<VecDeque<(Value, Value)>>,
    /// Slots of `atoms`, `symbols`, `pins`, and active `globals` that may hold nursery pointers.
    pub(crate) young_atoms: RefCell<Vec<u32>>,
    pub(crate) young_symbols: RefCell<Vec<u32>>,
    pub(crate) young_pins: RefCell<Vec<u32>>,
    pub(crate) young_globals: RefCell<Vec<u32>>,
}

impl RootSource<Value> for Roots {
    fn visit(&self, visit: &mut dyn FnMut(Value) -> Value) {
        self.visit_all(visit);
    }

    fn visit_young(&self, in_to: &dyn Fn(Value) -> bool, visit: &mut dyn FnMut(Value) -> Value) {
        self.visit_young_impl(in_to, visit);
    }
}

use metadata::FxHashMap;

pub struct HeapStore {
    heap: Rc<Heap<Value>>,
    shapes: RefCell<ShapeTable>,
    roots: Rc<Roots>,
    atom_numbers: RefCell<FxHashMap<Box<[u16]>, u32>>,
    meta: metadata::MetadataState,
    global_numbers: RefCell<FxHashMap<u32, u32>>,
    stamp: Cell<u64>,
    walked: Rc<Cell<u64>>,
    seed: Seed,
    /// The last `object::identity` given.
    identity: Cell<u32>,
    /// True if `identity` has ever approached its 24-bit wrap ceiling (disables `ProtoId` caching).
    identity_wrapped: Cell<bool>,
    /// The most places a table may have.
    table_most: u32,
    /// Cached root and freshly-furnished shape words (`0` = uncached, cleared on shape sweep).
    cached_shapes: metadata::CachedShapes,
}

fn oom(_: sg_heap::OutOfMemory) -> OutOfMemory {
    OutOfMemory
}

pub(crate) fn property_key(key: Key) -> PropertyKey {
    match key {
        Key::Index(i) => PropertyKey::index(i).expect("an index is below 2^32 - 1"),
        Key::Name(atom) => PropertyKey::string(atom),
        Key::Symbol(number) => PropertyKey::symbol(number),
        Key::Private(number) => PropertyKey::private(number),
    }
}

/// A listed key: never a private one.
pub(crate) fn vm_key(key: PropertyKey) -> Key {
    match key.as_index() {
        Some(i) => Key::Index(i),
        None if key.is_symbol() => Key::Symbol(key.number()),
        None => Key::Name(key.number()),
    }
}

#[inline(always)]
pub(crate) fn attributes(attrs: Attrs) -> Attributes {
    let mut out = Attributes::DATA.without(Attributes::DATA);
    if attrs.has(Attrs::WRITABLE) { out = out.with(Attributes::WRITABLE); }
    if attrs.has(Attrs::ENUMERABLE) { out = out.with(Attributes::ENUMERABLE); }
    if attrs.has(Attrs::CONFIGURABLE) { out = out.with(Attributes::CONFIGURABLE); }
    if attrs.has(Attrs::ACCESSOR) { out = out.with(Attributes::ACCESSOR); }
    out
}

#[inline(always)]
pub(crate) fn attrs(attributes: Attributes) -> Attrs {
    let mut bits = 0u8;
    if attributes.contains(Attributes::WRITABLE) { bits |= Attrs::WRITABLE.0; }
    if attributes.contains(Attributes::ENUMERABLE) { bits |= Attrs::ENUMERABLE.0; }
    if attributes.contains(Attributes::CONFIGURABLE) { bits |= Attrs::CONFIGURABLE.0; }
    if attributes.contains(Attributes::ACCESSOR) { bits |= Attrs::ACCESSOR.0; }
    Attrs(bits)
}

impl HeapStore {
    /// `registers`: the size of the register stack. `stress`: collect before every Nth allocation; 0 is only when
    /// the heap has grown. The hashes of its keys start from a random number, see [`HeapStore::with_seed`].
    pub fn new(registers: usize, stress: u32) -> Self {
        HeapStore::with_seed(registers, stress, RandomState::new().build_hasher().finish())
    }

    /// Lets no table have more than `most` places (a power of two), so that a test can fill one.
    pub fn with_table_most(self, most: u32) -> Self {
        HeapStore { table_most: most, ..self }
    }

    /// As [`HeapStore::new`], with the number a test wants its hashes to start from. No program can tell which it is.
    pub fn with_seed(registers: usize, stress: u32, seed: u64) -> Self {
        HeapStore::build(registers, stress, seed, 1 << 30)
    }

    /// As [`HeapStore::new`], with `most` bytes for old objects, so that a test can fill the heap.
    pub fn with_heap_most(registers: usize, most: usize) -> Self {
        HeapStore::build(registers, 0, RandomState::new().build_hasher().finish(), most)
    }

    fn build(registers: usize, stress: u32, seed: u64, max_old_bytes: usize) -> Self {
        let roots = Rc::new(Roots {
            registers: (0..registers).map(|_| Cell::new(Value::undefined())).collect(),
            top: Cell::new(0),
            pending: Cell::new(Value::undefined()),
            atoms: RefCell::default(),
            symbols: RefCell::default(),
            shape_symbols: RefCell::default(),
            turn_symbols: RefCell::default(),
            globals: RefCell::default(),
            realms: RefCell::new(vec![Some(Box::default())]),
            active_realm: Cell::new(0),
            global_atoms: RefCell::default(),
            pins: RefCell::default(),
            free_pins: RefCell::default(),
            kept_objects: RefCell::default(),
            pending_cleanups: RefCell::default(),
            young_atoms: RefCell::default(),
            young_symbols: RefCell::default(),
            young_pins: RefCell::default(),
            young_globals: RefCell::default(),
        });
        let heap = Rc::new(Heap::new(Config { stress, max_old_bytes, ..Config::default() }));
        heap.set_root_source(roots.clone());
        let store = HeapStore {
            heap,
            shapes: RefCell::new(ShapeTable::new()),
            roots,
            atom_numbers: RefCell::default(),
            meta: metadata::MetadataState::default(),
            global_numbers: RefCell::default(),
            stamp: Cell::new(0),
            walked: Rc::default(),
            seed: Seed::new(seed),
            identity: Cell::new(0),
            identity_wrapped: Cell::new(false),
            table_most: Room::MOST,
            cached_shapes: metadata::CachedShapes::default(),
        };
        for (i, text) in names::TEXTS.iter().enumerate() {
            let atom = store.intern(&text.encode_utf16().collect::<Vec<_>>()).expect("an empty heap has room");
            assert_eq!(atom as usize, i);
        }
        store
    }

    pub fn counters(&self) -> Counters {
        self.heap.counters()
    }

    /// Forces no collection until [`HeapStore::begin_stress`], so that a test need not build the library under them.
    #[cfg(feature = "hold-stress")]
    pub fn hold_stress(&self) {
        self.heap.hold_stress();
    }

    #[cfg(feature = "hold-stress")]
    pub fn begin_stress(&self) {
        self.heap.begin_stress();
    }

    /// How many keys and element slots have been walked so far, for tests that bound the work of an operation. It
    /// stays readable after the store has gone into an interpreter.
    pub fn walked(&self) -> Rc<Cell<u64>> {
        self.walked.clone()
    }

    fn count_walked(&self, more: u64) {
        self.walked.set(self.walked.get() + more);
    }

    /// Runs `f` on a handle of `value`, which must point at a live object of this heap or at nothing.
    fn with<R>(&self, value: Value, f: impl FnOnce(&Scope<Value>, Local) -> R) -> R {
        let scope = self.heap.scope();
        let local = handle(&scope, value);
        f(&scope, local)
    }

    /// The store's own slot `index` of an object.
    #[inline]
    fn fixed(&self, object: Value, index: u32) -> Value {
        self.heap.read_slot(object, EXTRA + index).expect("a live object with this internal slot")
    }

    #[inline]
    fn set_fixed(&self, object: Value, index: u32, value: Value) {
        assert!(self.heap.write_slot(object, EXTRA + index, value), "a live object with this internal slot");
    }

    /// A new object holding `proto`, with `slots` internal slots after the store's.
    fn object<'s>(
        &self,
        scope: &'s Scope<Value>,
        proto: Local,
        class: Class,
        slots: u8,
    ) -> Result<Local<'s>, OutOfMemory> {
        let mut shapes = self.shapes.borrow_mut();
        let shape = shapes.root(Root { proto: None, class: class as u8, inline_slots: INLINE });
        let object = object::new(scope, shape, &shapes, FIXED + u32::from(slots)).map_err(oom)?;
        object::set_extra(scope, &shapes, object, PROTO, proto);
        if class == Class::Array {
            object::set_extra(scope, &shapes, object, A, handle(scope, Value::int32(0)));
        }
        Ok(object)
    }

    /// The environment `value` holds or, for a function, stands for.
    fn env_of<'s>(&self, scope: &'s Scope<Value>, value: Local<'s>) -> Local<'s> {
        let raw = scope.get(value);
        if raw.kind() != sg_value::Kind::Object || scope.kind(value) != object::OBJECT_KIND {
            return value;
        }
        let shapes = self.shapes.borrow();
        let tag = object::extra(scope, &shapes, value, TAG).as_int32().map(|t| t & TAG_MASK);
        assert!(matches!(tag, Some(SCRIPT | SCRIPT_WITH_THIS)), "not an environment");
        handle(scope, object::extra(scope, &shapes, value, B))
    }

    /// The environment `depth` out from `env`.
    fn env_at<'s>(&self, scope: &'s Scope<Value>, env: Local<'s>, depth: u8) -> Local<'s> {
        let env = self.env_of(scope, env);
        for _ in 0..depth {
            scope.load_into(env, env, 0);
        }
        env
    }

    fn class_of(&self, scope: &Scope<Value>, object: Local) -> Class {
        let shapes = self.shapes.borrow();
        Class::from_u8(shapes.class(object::shape(scope, object))).expect("a class the store was given")
    }

    /// The realm ID stored on a `Class::Global` object (slot 0, defaulting to 0 if allocated with 0 slots).
    fn global_realm(&self, object: Value) -> u32 {
        self.heap.read_slot(object, EXTRA + FIXED).and_then(|v| v.as_int32()).unwrap_or(0) as u32
    }

    /// The `(realm, atom)` of `key` when it names a global: a name, on a live realm's global object.
    fn global_atom(&self, object: Value, key: Key) -> Option<(u32, u32)> {
        match key {
            Key::Name(atom) if self.class(object) == Class::Global => {
                let realm = self.global_realm(object);
                self.is_live_realm(realm).then_some((realm, atom))
            }
            _ => None,
        }
    }

    /// An array's `length` follows its indices.
    fn cover_index(&self, object: &Cell<Value>, key: Key) {
        if let Key::Index(i) = key {
            let array = object.get();
            if self.class(array) == Class::Array && i >= self.length(array) {
                self.set_fixed(array, A, Value::number(f64::from(i) + 1.0));
            }
        }
    }

    /// The table of a map or set, unless it has none.
    fn table_of<'s>(&self, scope: &'s Scope<Value>, map: Local) -> Option<Local<'s>> {
        let table = object::extra(scope, &self.shapes.borrow(), map, A);
        table.is_heap_pointer().then(|| handle(scope, table))
    }

    /// The number the next entry of a map or set gets. Below 2^53: a program cannot add that many.
    fn next_number(&self, scope: &Scope<Value>, map: Local) -> u64 {
        let number = object::extra(scope, &self.shapes.borrow(), map, B);
        number.as_int32().map(f64::from).or_else(|| number.as_f64()).unwrap_or(0.0) as u64
    }

    /// Gives a map or set a table with `places` places and the live entries of `old`. Without memory it keeps `old`.
    fn remake<'s>(
        &self,
        scope: &'s Scope<Value>,
        map: Local,
        old: Option<Local>,
        places: u32,
    ) -> Result<Local<'s>, OutOfMemory> {
        let (values, next) = (self.class_of(scope, map) == Class::Map, self.next_number(scope, map));
        let new = table::rebuild(scope, &TableKeys(self), old, values, places, next).map_err(oom)?;
        object::set_extra(scope, &self.shapes.borrow(), map, A, new);
        Ok(new)
    }

    fn with_realm_globals<R>(&self, realm: u32, f: impl FnOnce(&[Global]) -> R) -> Option<R> {
        if realm == self.roots.active_realm.get() {
            Some(f(&self.roots.globals.borrow()))
        } else {
            let realms = self.roots.realms.borrow();
            let slot = realms.get(realm as usize).and_then(|r| r.as_ref())?;
            Some(f(&slot.globals))
        }
    }

    fn with_realm_globals_mut<R>(&self, realm: u32, f: impl FnOnce(&mut Vec<Global>) -> R) -> Option<R> {
        if realm == self.roots.active_realm.get() {
            Some(f(&mut self.roots.globals.borrow_mut()))
        } else {
            let mut realms = self.roots.realms.borrow_mut();
            let slot = realms.get_mut(realm as usize).and_then(|r| r.as_mut())?;
            Some(f(&mut slot.globals))
        }
    }

    fn define_global(&self, realm: u32, atom: u32, attrs: Attrs, value: Value, setter: Value) {
        let number = self.global(atom) as usize;
        self.stamp.set(self.stamp.get() + 1);
        let atoms = self.roots.global_atoms.borrow();
        self.with_realm_globals_mut(realm, |globals| {
            while globals.len() <= number {
                let a = atoms[globals.len()];
                globals.push(Global {
                    atom: a,
                    present: false,
                    attrs: Attrs::NONE,
                    value: Value::hole(),
                    setter: Value::undefined(),
                    stamp: 0,
                    lex_state: 0,
                    lex_value: Value::hole(),
                });
            }
            let global = &mut globals[number];
            if !global.present {
                global.stamp = self.stamp.get();
            }
            (global.present, global.attrs, global.value, global.setter) = (true, attrs, value, setter);
        });
        drop(atoms);
        if self.heap.is_young(value) || self.heap.is_young(setter) {
            self.note_young_global(realm, number as u32, if self.heap.is_young(value) { value } else { setter });
        }
    }

    fn allocate_env(&self, scope: &Scope<Value>, outer: Local, slots: u32) -> Result<Value, OutOfMemory> {
        let env = scope.alloc(ENV_KIND, slots + 1).map_err(oom)?;
        scope.store(env, 0, outer);
        let hole = handle(scope, Value::hole());
        (1..=slots).for_each(|i| scope.store(env, i, hole));
        Ok(scope.get(env))
    }
}

/// A handle on a value the interpreter holds.
fn handle<'s>(scope: &'s Scope<Value>, value: Value) -> Local<'s> {
    scope.checked(value).expect("a value that is stale or not of this heap")
}

/// How many limbs a BigInt with this first word has.
fn limbs(word: u64) -> u32 {
    word as u32 >> 1
}

fn room(scope: &Scope<Value>, table: Local) -> Room {
    let table::Size { places, used, live } = table::size(scope, table);
    Room { places, used, live }
}

/// A key in the form an entry holds it: a number in its one form, where 0 is never negative.
fn table_key<'s>(scope: &'s Scope<Value>, key: Value) -> Local<'s> {
    let number = key.as_int32().map(f64::from).or_else(|| key.as_f64());
    handle(scope, number.map_or(key, |d| Value::number(d + 0.0)))
}

/// What this store knows of the keys in its tables.
struct TableKeys<'a>(&'a HeapStore);

impl TableKeys<'_> {
    /// Lends the units of a string.
    fn units<R>(&self, scope: &Scope<Value>, string: Local, f: impl FnOnce(&[u16]) -> R) -> R {
        let length = scope.data(string, 0) as u32;
        self.0.heap.lend_units(scope.get(string), 1, length, f).expect("the units of a string")
    }
}

impl table::Keys for TableKeys<'_> {
    fn hash(&self, scope: &Scope<Value>, key: Local) -> u32 {
        let HeapStore { seed, identity, .. } = self.0;
        let value = scope.get(key);
        match value.kind() {
            sg_value::Kind::String | sg_value::Kind::BigInt => {
                let word = scope.data(key, 0);
                let known = (word >> 32) as u32;
                if known != 0 {
                    return known;
                }
                let hash = if value.kind() == sg_value::Kind::String {
                    self.units(scope, key, |units| seed.units(units))
                } else {
                    seed.words((0..=limbs(word)).map(|i| scope.data(key, i)))
                };
                scope.set_data(key, 0, word | u64::from(hash) << 32);
                hash
            }
            sg_value::Kind::Symbol => seed.word(scope.peek(key, NUMBER).bits()),
            sg_value::Kind::Object => {
                if self.0.identity.get() >= 0xFF_FFF0 {
                    self.0.identity_wrapped.set(true);
                }
                seed.word(object::identity(scope, key, identity).into())
            }
            _ => seed.word(value.bits()),
        }
    }

    fn equal(&self, scope: &Scope<Value>, a: Local, b: Local) -> bool {
        let kind = scope.get(a).kind();
        if !matches!(kind, sg_value::Kind::String | sg_value::Kind::BigInt) || scope.get(b).kind() != kind {
            return false;
        }
        let (one, two) = (scope.data(a, 0), scope.data(b, 0));
        // Two hashes that are both known and differ say it without the rest.
        if one as u32 != two as u32 || (one >> 32 != 0 && two >> 32 != 0 && one != two) {
            return false;
        }
        if kind == sg_value::Kind::BigInt {
            return (1..=limbs(one)).all(|i| scope.data(a, i) == scope.data(b, i));
        }
        self.units(scope, a, |a| self.units(scope, b, |b| a == b))
    }
}

impl Store for HeapStore {
    type V = Value;
    const TABLES: bool = true;

    fn registers(&self) -> &[Cell<Value>] {
        &self.roots.registers
    }

    fn set_top(&self, top: usize) {
        debug_assert!(top <= self.roots.registers.len());
        self.roots.top.set(top);
    }

    fn top(&self) -> usize {
        self.roots.top.get()
    }

    fn new_string(&self, units: &[u16]) -> Result<Value, OutOfMemory> {
        let length = u32::try_from(units.len()).map_err(|_| OutOfMemory)?;
        let scope = self.heap.scope();
        let string = scope.alloc_data(STRING_KIND, 1 + length.div_ceil(4)).map_err(oom)?;
        scope.set_data(string, 0, length.into());
        assert!(self.heap.write_units(scope.get(string), 1, 0, units), "string units fit");
        Ok(scope.get(string))
    }

    fn concat_strings(&self, a: &Cell<Value>, b: &Cell<Value>) -> Result<Value, OutOfMemory> {
        self.concat_strings_impl(a, b)
    }

    /// `f` gets the units where they are, so while it runs the store may be read and nothing more: allocating,
    /// collecting and writing into a data object panic.
    fn with_string<R>(&self, string: Value, f: impl FnOnce(&[u16]) -> R) -> R {
        assert_eq!(self.heap.kind_of(string), Some(STRING_KIND), "not a string");
        // The length is the low half of the first word.
        let length = self.heap.read_data(string, 0).expect("a string's length") as u32;
        self.heap.lend_units(string, 1, length, f).expect("the units are inside the string")
    }

    fn new_bigint(&self, negative: bool, limbs: &[u64]) -> Result<Value, OutOfMemory> {
        debug_assert!(limbs.last() != Some(&0) && !(negative && limbs.is_empty()), "not in the one form a bigint has");
        let words = u32::try_from(limbs.len()).ok().and_then(|n| n.checked_add(1)).ok_or(OutOfMemory)?;
        let scope = self.heap.scope();
        let bigint = scope.alloc_data(BIGINT_KIND, words).map_err(oom)?;
        scope.set_data(bigint, 0, (limbs.len() as u64) << 1 | u64::from(negative));
        for (i, &limb) in (1..).zip(limbs) {
            scope.set_data(bigint, i, limb);
        }
        Ok(scope.get(bigint))
    }

    /// `f` gets a copy of the limbs, as with a string's units.
    fn with_bigint<R>(&self, bigint: Value, f: impl FnOnce(bool, &[u64]) -> R) -> R {
        assert_eq!(self.heap.kind_of(bigint), Some(BIGINT_KIND), "not a bigint");
        let word = |i| self.heap.read_data(bigint, i).expect("a word of the bigint");
        let head = word(0);
        let limbs: Vec<u64> = (1..=limbs(head)).map(word).collect();
        f(head & 1 == 1, &limbs)
    }

    fn keep_bigint(&self, negative: bool, limbs: &[u64]) -> Result<u32, OutOfMemory> {
        self.keep_bigint_impl(negative, limbs)
    }

    fn new_symbol(&self, description: &Cell<Value>) -> Result<Value, OutOfMemory> {
        self.new_symbol_impl(description, false)
    }

    fn new_private_symbol(&self, description: &Cell<Value>) -> Result<Value, OutOfMemory> {
        self.new_symbol_impl(description, true)
    }

    fn symbol_key(&self, symbol: Value) -> Key {
        self.symbol_key_impl(symbol)
    }

    fn key_symbol(&self, key: Key) -> Value {
        let Key::Symbol(number) = key else { panic!("not a symbol's key") };
        self.symbol_value(number)
    }

    fn symbol_description(&self, symbol: Value) -> Value {
        assert_eq!(self.heap.kind_of(symbol), Some(SYMBOL_KIND), "not a symbol");
        self.heap.read_slot(symbol, DESCRIPTION).expect("a symbol's description")
    }

    fn intern(&self, units: &[u16]) -> Result<u32, OutOfMemory> { self.intern_impl(units) }
    fn pin_atom(&self, atom: u32) { self.pin_atom_impl(atom); }
    fn sweep_metadata(&self) { self.sweep_metadata_at_turn_end(); }
    fn atom(&self, atom: u32) -> Value { self.atom_impl(atom) }

    fn new_env(&self, outer: &Cell<Value>, slots: u16) -> Result<Value, OutOfMemory> {
        self.new_env_impl(outer, slots)
    }

    fn copy_env(&self, env: &Cell<Value>) -> Result<Value, OutOfMemory> {
        let scope = self.heap.scope();
        let from = handle(&scope, env.get());
        assert_eq!(scope.kind(from), ENV_KIND, "not an environment");
        let copy = scope.alloc(ENV_KIND, scope.slots(from)).map_err(oom)?;
        for i in 0..scope.slots(from) {
            let each = scope.child();
            let value = each.load(from, i);
            each.store(copy, i, value);
        }
        Ok(scope.get(copy))
    }

    fn env_get(&self, env: Value, depth: u8, slot: u16) -> Value { self.env_get_impl(env, depth, slot) }
    fn env_set(&self, env: Value, depth: u8, slot: u16, value: Value) { self.env_set_impl(env, depth, slot, value); }

    fn new_function(
        &self,
        code: u32,
        env: &Cell<Value>,
        this: Option<&Cell<Value>>,
        proto: &Cell<Value>,
    ) -> Result<Value, OutOfMemory> {
        self.new_function_impl(code, env, this, proto)
    }

    fn new_native_as(&self, native: u32, proto: &Cell<Value>, class: Class, slots: u8) -> Result<Value, OutOfMemory> {
        let scope = self.heap.scope();
        let proto = handle(&scope, proto.get());
        let function = self.object(&scope, proto, class, slots)?;
        let shapes = self.shapes.borrow();
        let tag = pack_tag(NATIVE, self.roots.active_realm.get());
        object::set_extra(&scope, &shapes, function, TAG, handle(&scope, Value::int32(tag)));
        object::set_extra(&scope, &shapes, function, A, handle(&scope, Value::int32(native as i32)));
        Ok(scope.get(function))
    }

    fn callable(&self, object: Value) -> Option<Callable<Value>> {
        if Word::kind(object) != Kind::Object {
            return None;
        }
        let (tag, id) = self.heap.read_pair(object, object::OBJECT_KIND, EXTRA + TAG)?;
        let raw = tag.as_int32()?;
        let code = id.as_int32().expect("a function's code") as u32;
        Some(match raw & TAG_MASK {
            NATIVE => Callable::Native { code, realm: (raw >> 2) as u32 },
            SCRIPT => Callable::Script { code, realm: (raw >> 2) as u16, this: None },
            _ => Callable::Script { code, realm: (raw >> 2) as u16, this: Some(self.fixed(object, C)) },
        })
    }

    fn new_object(&self, proto: &Cell<Value>, class: Class, slots: u8) -> Result<Value, OutOfMemory> {
        self.new_object_impl(proto, class, slots)
    }

    #[inline]
    fn class(&self, object: Value) -> Class {
        let bits = self.heap.shape_of(object).expect("a live object");
        let raw = ((bits >> object::CLASS_AT) & object::CLASS_MASK) as u8;
        Class::from_u8(raw).expect("a class the store was given")
    }

    fn slot(&self, object: Value, slot: u8) -> Value {
        self.fixed(object, FIXED + u32::from(slot))
    }

    fn set_slot(&self, object: Value, slot: u8, value: Value) {
        self.set_fixed(object, FIXED + u32::from(slot), value);
    }

    fn proto(&self, object: Value) -> Value {
        self.fixed(object, PROTO)
    }

    fn set_proto(&self, object: Value, proto: Value) {
        self.set_proto_impl(object, proto);
    }

    fn extensible(&self, object: Value) -> bool {
        let bits = self.heap.shape_of(object).expect("a live object") as u32;
        let id = sg_object::ShapeId::from_bits(bits).expect("an object with a shape");
        self.shapes.borrow().is_extensible(id)
    }

    fn prevent_extensions(&self, object: Value) {
        let mut shapes = self.shapes.borrow_mut();
        self.with(object, |scope, object| {
            let next = shapes.prevent_extensions(object::shape(scope, object));
            object::set_shape(scope, object, next);
        });
        drop(shapes);
        self.bump_shape_epoch_if_proto(object);
    }

    #[inline]
    fn own(&self, object: Value, key: Key) -> Option<Own<Value>> {
        self.own_impl(object, key)
    }

    fn define_data(
        &self,
        object: &Cell<Value>,
        key: Key,
        attrs: Attrs,
        value: &Cell<Value>,
    ) -> Result<(), OutOfMemory> {
        debug_assert!(!attrs.accessor());
        if let Some((realm, atom)) = self.global_atom(object.get(), key) {
            self.define_global(realm, atom, attrs, value.get(), Value::undefined());
            return Ok(());
        }
        if let Key::Symbol(number) = key {
            self.root_shape_symbol(number);
        }
        {
            let scope = self.heap.scope();
            let target = handle(&scope, object.get());
            let value = handle(&scope, value.get());
            let mut shapes = self.shapes.borrow_mut();
            object::define_data(&scope, &mut shapes, target, property_key(key), attributes(attrs), value)
                .map_err(oom)?;
        }
        self.bump_shape_epoch_if_proto(object.get());
        self.cover_index(object, key);
        Ok(())
    }

    fn define_accessor(
        &self,
        object: &Cell<Value>,
        key: Key,
        attrs: Attrs,
        getter: &Cell<Value>,
        setter: &Cell<Value>,
    ) -> Result<(), OutOfMemory> {
        debug_assert!(attrs.accessor());
        if let Some((realm, atom)) = self.global_atom(object.get(), key) {
            self.define_global(realm, atom, attrs, getter.get(), setter.get());
            return Ok(());
        }
        if let Key::Symbol(number) = key {
            self.root_shape_symbol(number);
        }
        {
            let scope = self.heap.scope();
            let target = handle(&scope, object.get());
            let getter = handle(&scope, getter.get());
            let setter = handle(&scope, setter.get());
            let mut shapes = self.shapes.borrow_mut();
            object::define_accessor(&scope, &mut shapes, target, property_key(key), attributes(attrs), getter, setter)
                .map_err(oom)?;
        }
        self.bump_shape_epoch_if_proto(object.get());
        self.cover_index(object, key);
        Ok(())
    }

    #[inline]
    fn put(&self, object: Value, key: Key, value: Value) {
        self.put_impl(object, key, value);
    }

    #[inline]
    fn put_element(&self, object: &Cell<Value>, index: u32, value: &Cell<Value>) -> Result<bool, OutOfMemory> {
        self.put_element_impl(object, index, value)
    }

    fn remove(&self, object: Value, key: Key) {
        if let Some((realm, atom)) = self.global_atom(object, key) {
            let number = self.global(atom) as usize;
            self.with_realm_globals_mut(realm, |globals| {
                if let Some(g) = globals.get_mut(number) {
                    (g.present, g.value, g.setter) = (false, Value::hole(), Value::undefined());
                }
            });
            return;
        }
        let mut shapes = self.shapes.borrow_mut();
        self.with(object, |scope, object| object::remove(scope, &mut shapes, object, property_key(key)));
        drop(shapes);
        self.bump_shape_epoch_if_proto(object);
    }

    fn own_keys(&self, object: Value, out: &mut Vec<Key>) {
        let mut keys = Vec::new();
        {
            let shapes = self.shapes.borrow();
            self.with(object, |scope, object| object::own_keys(scope, &shapes, object, &mut keys));
        }
        self.count_walked(keys.len() as u64);
        let indices = keys.iter().take_while(|k| k.as_index().is_some()).count();
        out.extend(keys[..indices].iter().copied().map(vm_key));
        match self.class(object) {
            Class::Array => out.push(names::LENGTH),
            Class::Global => {
                let realm = self.global_realm(object);
                self.with_realm_globals(realm, |globals| {
                    let mut present: Vec<&Global> = globals.iter().filter(|g| g.present).collect();
                    present.sort_unstable_by_key(|g| g.stamp);
                    out.extend(present.into_iter().map(|g| Key::Name(g.atom)));
                });
            }
            _ => {}
        }
        out.extend(keys[indices..].iter().copied().map(vm_key));
    }

    fn length(&self, array: Value) -> u32 {
        let length = self.fixed(array, A);
        let length = length.as_int32().map(f64::from).or_else(|| length.as_f64());
        length.expect("an array's length") as u32
    }

    fn set_length(&self, array: Value, length: u32) {
        // A longer array has nothing to lose: every index is below the old length.
        if length < self.length(array) {
            let mut shapes = self.shapes.borrow_mut();
            let walked = self.with(array, |scope, array| object::truncate(scope, &mut shapes, array, length));
            self.count_walked(walked);
        }
        self.set_fixed(array, A, Value::number(length.into()));
    }

    fn last_fixed_index(&self, array: Value, from: u32) -> Option<u32> {
        let shapes = self.shapes.borrow();
        self.with(array, |scope, array| object::last_fixed_index(scope, &shapes, array, from))
    }

    fn length_writable(&self, array: Value) -> bool {
        self.fixed(array, B).as_bool() != Some(false)
    }

    fn freeze_length(&self, array: Value) {
        self.set_fixed(array, B, Value::bool(false));
    }

    fn table_len(&self, table: Value) -> u32 {
        self.with(table, |scope, map| self.table_of(scope, map).map_or(0, |table| table::size(scope, table).live))
    }

    fn table_get(&self, table: Value, key: Value) -> Option<Value> {
        self.with(table, |scope, map| {
            let table = self.table_of(scope, map)?;
            let place = table::find(scope, &TableKeys(self), table, table_key(scope, key))?;
            Some(table::value(scope, table, place))
        })
    }

    fn table_put(&self, table: &Cell<Value>, key: &Cell<Value>, value: &Cell<Value>) -> Result<Put, OutOfMemory> {
        let scope = self.heap.scope();
        let keys = TableKeys(self);
        let map = handle(&scope, table.get());
        let (key, value) = (table_key(&scope, key.get()), handle(&scope, value.get()));
        let old = self.table_of(&scope, map);
        if let Some((table, place)) = old.and_then(|table| Some((table, table::find(&scope, &keys, table, key)?))) {
            table::set_value(&scope, table, place, value);
            return Ok(Put::Done);
        }
        let room = old.map_or(Room::NONE, |table| room(&scope, table));
        let Some(places) = room.for_one_more(self.table_most) else { return Ok(Put::Full) };
        let number = self.next_number(&scope, map);
        let table = match old {
            Some(table) if room.used < room.places => table,
            _ => self.remake(&scope, map, old, places)?,
        };
        table::append(&scope, &keys, table, key, value, number);
        let next = handle(&scope, Value::number((number + 1) as f64));
        object::set_extra(&scope, &self.shapes.borrow(), map, B, next);
        Ok(Put::Done)
    }

    fn table_remove(&self, table: &Cell<Value>, key: &Cell<Value>) -> bool {
        let scope = self.heap.scope();
        let map = handle(&scope, table.get());
        let Some(table) = self.table_of(&scope, map) else { return false };
        let key = table_key(&scope, key.get());
        let Some(place) = table::find(&scope, &TableKeys(self), table, key) else { return false };
        table::remove(&scope, table, place);
        let room = room(&scope, table);
        if room.after_deletion() != room.places {
            // Without memory for a smaller table the larger one stays, which is as right.
            let _ = self.remake(&scope, map, Some(table), room.after_deletion());
        }
        true
    }

    fn table_clear(&self, table: Value) {
        self.set_fixed(table, A, Value::undefined());
    }

    fn table_next(&self, table: Value, from: Cursor) -> Option<(Value, Value, Cursor)> {
        self.with(table, |scope, map| {
            let entry = table::next(scope, self.table_of(scope, map)?, from.number, from.place)?;
            let after = Cursor { number: entry.number + 1, place: entry.place + 1 };
            Some((entry.key, entry.value, after))
        })
    }

    // All of these are the heap's own. What it does not limit is how long one piece can be.

    fn new_bytes(&self, length: u64, maximum: Option<u64>) -> Result<Value, OutOfMemory> {
        if length > MOST_BYTES {
            return Err(OutOfMemory);
        }
        let scope = self.heap.scope();
        let bytes = scope.alloc_bytes(BYTES_KIND, length, maximum).map_err(oom)?;
        Ok(scope.get(bytes))
    }

    fn bytes_info(&self, bytes: Value) -> BytesInfo {
        let sg_heap::BytesInfo { length, maximum, detached } = self.heap.bytes_info(bytes).expect("not bytes");
        BytesInfo { length, maximum, detached }
    }
    fn is_bytes_transferable(&self, bytes: Value) -> bool { self.heap.is_bytes_transferable(bytes) }

    fn set_bytes_length(&self, bytes: &Cell<Value>, length: u64) -> Result<bool, OutOfMemory> {
        // One that cannot be so long says so first, as in every store.
        if length > MOST_BYTES && self.bytes_info(bytes.get()).maximum.is_some_and(|maximum| length <= maximum) {
            return Err(OutOfMemory);
        }
        self.with(bytes.get(), |scope, bytes| scope.set_bytes_length(bytes, length).map_err(oom))
    }

    fn transfer_bytes(
        &self,
        bytes: &Cell<Value>,
        length: u64,
        maximum: Option<u64>,
    ) -> Result<Option<Value>, OutOfMemory> {
        if length > MOST_BYTES && !self.bytes_info(bytes.get()).detached {
            return Err(OutOfMemory);
        }
        self.with(bytes.get(), |scope, bytes| {
            let moved = scope.transfer_bytes(bytes, length, maximum).map_err(oom)?;
            Ok(moved.map(|moved| scope.get(moved)))
        })
    }

    fn copy_bytes(&self, from: (Value, u64), to: (Value, u64), count: u64) -> bool {
        self.heap.copy_bytes((from.0, from.1), (to.0, to.1), count)
    }

    #[inline]
    fn read_bytes<const N: usize>(&self, bytes: Value, at: u64) -> Option<[u8; N]> { self.heap.read_bytes(bytes, at) }

    #[inline]
    fn write_bytes<const N: usize>(&self, bytes: Value, at: u64, value: [u8; N]) -> bool { self.heap.write_bytes(bytes, at, value) }

    fn global(&self, atom: u32) -> u32 {
        *self.global_numbers.borrow_mut().entry(atom).or_insert_with(|| {
            let mut atoms = self.roots.global_atoms.borrow_mut();
            atoms.push(atom);
            u32::try_from(atoms.len() - 1).expect("fewer than 2^32 globals")
        })
    }

    fn global_get(&self, global: u32) -> Value {
        let globals = self.roots.globals.borrow();
        let Some(g) = globals.get(global as usize) else { return Value::hole() };
        if g.lex_state != 0 {
            return g.lex_value;
        }
        if g.present && !g.attrs.accessor() {
            g.value
        } else {
            Value::hole()
        }
    }

    fn global_put(&self, global: u32, value: Value) -> bool {
        let wrote = {
            let mut globals = self.roots.globals.borrow_mut();
            let Some(g) = globals.get_mut(global as usize) else { return false };
            if g.lex_state != 0 {
                if g.lex_state == 1 && g.lex_value.kind() != sg_value::Kind::Hole {
                    g.lex_value = value;
                    true
                } else {
                    false
                }
            } else {
                let plain = g.present && !g.attrs.accessor() && g.attrs.writable();
                if plain {
                    g.value = value;
                }
                plain
            }
        };
        if wrote && self.heap.is_young(value) {
            self.roots.young_globals.borrow_mut().push(global);
        }
        wrote
    }

    fn global_has_lex(&self, global: u32) -> bool { self.global_has_lex_impl(global) }
    fn global_lex_status(&self, global: u32) -> u8 { self.global_lex_status_impl(global) }
    fn global_declare_lex(&self, global: u32, immutable: bool) { self.global_declare_lex_impl(global, immutable); }
    fn global_init_lex(&self, global: u32, value: Value) { self.global_init_lex_impl(global, value); }

    fn set_pending(&self, value: Value) {
        self.roots.pending.set(value);
    }

    fn take_pending(&self) -> Value {
        self.roots.pending.replace(Value::undefined())
    }

    fn pin(&self, value: Value) -> u32 { self.pin_impl(value) }
    fn pinned(&self, handle: u32) -> Value { self.pinned_impl(handle) }
    fn set_pinned(&self, handle: u32, value: Value) { self.set_pinned_impl(handle, value); }
    fn unpin(&self, handle: u32) { self.unpin_impl(handle); }

    fn function_realm(&self, function: Value) -> u32 {
        if Word::kind(function) != Kind::Object || self.heap.kind_of(function) != Some(object::OBJECT_KIND) {
            return 0;
        }
        self.fixed(function, TAG).as_int32().map_or(0, |t| (t >> 2) as u32)
    }

    fn active_realm(&self) -> u32 {
        self.roots.active_realm.get()
    }

    fn new_realm(&self) -> Option<u32> {
        let mut realms = self.roots.realms.borrow_mut();
        let id = u16::try_from(realms.len()).ok()?;
        realms.push(Some(Box::default()));
        Some(id.into())
    }

    fn switch_realm(&self, realm: u32) {
        self.switch_realm_impl(realm);
    }

    fn drop_realm(&self, realm: u32) {
        self.drop_realm_impl(realm);
    }

    fn realm_global(&self, realm: u32) -> Value {
        if realm == self.roots.active_realm.get() {
            self.roots.registers[intrinsic::GLOBAL].get()
        } else {
            self.roots
                .realms
                .borrow()
                .get(realm as usize)
                .and_then(|r| r.as_ref())
                .expect("a live realm")
                .regs[intrinsic::GLOBAL]
        }
    }

    fn alloc_host(&self, proto: &Cell<Value>, class: Class, slots: u8, payload: Box<dyn std::any::Any>) -> Result<Value, OutOfMemory> {
        self.alloc_host_impl(proto, class, slots, payload)
    }
    fn with_host_data<R>(&self, object: Value, f: impl FnOnce(&dyn std::any::Any) -> R) -> Option<R> { self.with_host_data_impl(object, f) }
    fn take_host_data(&self, object: Value) -> Option<Box<dyn std::any::Any>> { self.take_host_data_impl(object) }
    fn pending_finalizers(&self) -> usize { self.pending_finalizers_impl() }
    fn release_finalized(&self) -> usize { self.release_finalized_impl() }
    fn take_bytes(&self, bytes: Vec<u8>) -> Result<Value, OutOfMemory> { self.take_bytes_impl(bytes) }
    fn external_bytes(&self) -> usize { self.external_bytes_impl() }
    fn collect(&self) { self.collect_impl(); }
    fn weak_map_get(&self, map: Value, key: Value) -> Option<Value> { self.weak_map_get_impl(map, key) }
    fn weak_map_set(&self, map: &Cell<Value>, key: &Cell<Value>, value: &Cell<Value>) -> Result<(), OutOfMemory> { self.weak_map_set_impl(map, key, value) }
    fn weak_map_delete(&self, map: Value, key: Value) -> bool { self.weak_map_delete_impl(map, key) }
    fn weak_set_has(&self, set: Value, key: Value) -> bool { self.weak_set_has_impl(set, key) }
    fn weak_set_add(&self, set: &Cell<Value>, key: &Cell<Value>) -> Result<(), OutOfMemory> { self.weak_set_add_impl(set, key) }
    fn weak_set_delete(&self, set: Value, key: Value) -> bool { self.weak_set_delete_impl(set, key) }
    fn new_weak_ref(&self, target: &Cell<Value>) -> Result<Value, OutOfMemory> { self.new_weak_ref_impl(target) }
    fn weak_ref_deref(&self, cell: Value) -> Option<Value> { self.weak_ref_deref_impl(cell) }
    fn clear_kept_objects(&self) { self.clear_kept_objects_impl(); }
    fn new_finalizer_cell(&self, target: &Cell<Value>, registry: &Cell<Value>, held: &Cell<Value>) -> Result<Value, OutOfMemory> { self.new_finalizer_cell_impl(target, registry, held) }
    fn cancel_finalizer_cell(&self, cell: Value) -> bool { self.cancel_finalizer_cell_impl(cell) }
    fn is_finalizer_live(&self, cell: Value) -> bool { self.is_finalizer_live_impl(cell) }
    fn drain_cleared_finalizers(&self) { self.drain_cleared_finalizers_impl(); }
    fn with_elements<R>(&self, object: Value, f: impl FnOnce(&[Value]) -> R) -> Option<R> { self.with_elements_impl(object, f) }
    fn pop_pending_cleanup(&self) -> Option<(Value, Value)> { self.pop_pending_cleanup_impl() }
    #[inline(always)]
    fn shape_epoch(&self) -> u64 { self.meta.shape_epoch.get() }
    #[inline(always)]
    fn value_registers(&self) -> Option<&[Cell<Value>]> { Some(&self.roots.registers) }
    #[inline(always)]
    fn nursery_range(&self) -> (u64, u64) { self.heap.active_nursery_range() }
    #[inline]
    fn jit_write_barrier(&self, object: Value, slot: u32, value: Value) { self.heap.write_barrier_after_jit_store(object, slot, value); }
    #[inline]
    fn object_shape(&self, object: Value) -> u32 { self.object_shape_impl(object) }
    #[inline]
    fn ic_get(&self, object: Value, ic: PropIc) -> Option<Value> { self.ic_get_impl(object, ic) }
    #[inline]
    fn ic_set(&self, object: Value, ic: PropIc, value: Value) -> bool { self.ic_set_impl(object, ic, value) }
    #[inline]
    fn ic_define(&self, object: Value, ic: PropIc, value: Value) -> bool { self.ic_define_impl(object, ic, value) }
    fn ic_plan_get(&self, object: Value, key: Key) -> Option<PropIc> { self.ic_plan_get_impl(object, key) }
    fn ic_plan_set(&self, object: Value, from_shape: u32, key: Key) -> Option<PropIc> { self.ic_plan_set_impl(object, from_shape, key) }
    fn ic_plan_define(&self, object: Value, from_shape: u32, key: Key) -> Option<PropIc> { self.ic_plan_define_impl(object, from_shape, key) }
    #[inline]
    fn ic_get_elem(&self, object: Value, index: u32) -> Option<Value> { self.ic_get_elem_impl(object, index) }
    #[inline]
    fn ic_append_elem(&self, object: Value, index: u32, value: Value) -> bool { self.ic_append_elem_impl(object, index, value) }
    #[inline]
    fn push_element(&self, object: &Cell<Value>, value: &Cell<Value>) -> Result<Option<u32>, OutOfMemory> { self.push_element_impl(object, value) }
    #[inline]
    fn pop_element(&self, object: &Cell<Value>) -> Option<Value> { self.pop_element_impl(object) }
    #[inline]
    fn ic_set_elem(&self, object: Value, index: u32, value: Value) -> bool { self.ic_set_elem_impl(object, index, value) }
    fn ic_plan_elem(&self, object: Value) -> Option<PropIc> { self.ic_plan_elem_impl(object) }
    #[inline]
    fn ic_get_keyed(&self, object: Value, key: Value, ic: PropIc) -> Option<Value> { self.ic_get_keyed_impl(object, key, ic) }
    #[inline]
    fn ic_set_keyed(&self, object: Value, key: Value, ic: PropIc, value: Value) -> bool { self.ic_set_keyed_impl(object, key, ic, value) }
    fn ic_plan_keyed_get(&self, object: Value, key: Value) -> Option<PropIc> { self.ic_plan_keyed_get_impl(object, key) }
    fn ic_plan_keyed_set(&self, object: Value, key: Value) -> Option<PropIc> { self.ic_plan_keyed_set_impl(object, key) }
    fn own_for_in_keys(&self, object: Value, out: &mut Vec<(Key, bool)>) -> bool { self.own_for_in_keys_impl(object, out) }
    fn furnish_function(&self, function: &Cell<Value>, length: u16, name: u32, obj_proto: Option<&Cell<Value>>) -> Result<bool, OutOfMemory> { self.furnish_function_impl(function, length, name, obj_proto) }
    fn new_arguments(&self, proto: &Cell<Value>, callee_or_thrower: &Cell<Value>, array_values: &Cell<Value>, mapped: bool, args: &[Cell<Value>]) -> Result<Option<Value>, OutOfMemory> { self.new_arguments_impl(proto, callee_or_thrower, array_values, mapped, args) }
    fn with_dense_arguments<R>(&self, object: Value, f: impl FnOnce(&[Value]) -> R) -> Option<R> { self.with_dense_arguments_impl(object, f) }
    #[inline]
    fn string_key(&self, string: &Cell<Value>) -> Result<Key, OutOfMemory> { self.string_key_impl(string) }
    #[inline(always)]
    fn script_function_tag(&self, realm: u32) -> u32 { self.script_function_tag_impl(realm) }
    #[inline]
    fn shape_now(&self, object: Value) -> Option<ShapeNow> { self.shape_now_impl(object) }
    fn listing(&self, object: Value, what: Listed, out: &mut Vec<(Key, u32)>) -> Option<ShapeNow> { self.listing_impl(object, what, out) }
    fn inherits_no_names(&self, object: Value) -> bool { self.inherits_no_names_impl(object) }
    #[inline]
    fn listed_value(&self, object: Value, place: u32) -> Value { self.listed_value_impl(object, place) }
    fn descriptor_fields(&self, object: Value, object_proto: Value) -> Option<[Option<Value>; 6]> { self.descriptor_fields_impl(object, object_proto) }
    fn packed_array(&self, proto: &Cell<Value>, values: &[Cell<Value>]) -> Option<Value> { self.packed_array_impl(proto, values) }
}
