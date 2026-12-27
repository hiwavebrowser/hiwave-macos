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
use sg_object::{object, table, Attributes, PropertyKey, Root, Seed, ShapeTable};
use sg_value::Value;
use sg_vm::{
    intrinsic, is_agent_register, names, Attrs, BytesInfo, Callable, Class, Cursor, Key, Kind, OutOfMemory, Own, Put,
    Room, Store, Word, MOST_BYTES,
};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::rc::Rc;

mod buffer_source;
mod metadata;
mod weak;

pub(crate) const WELL_KNOWN_SYMBOLS: usize = Key::WELL_KNOWN.len();

const ENV_KIND: u16 = object::FIRST_FREE_KIND;
const BYTES_KIND: u16 = object::FIRST_FREE_KIND + 1;
const WEAK_TABLE_KIND: u16 = object::FIRST_FREE_KIND + 2;
const WEAK_CELL_KIND: u16 = object::FIRST_FREE_KIND + 3;
const EPHEMERON_KIND: u16 = object::FIRST_FREE_KIND + 4;
const FINALIZER_KIND: u16 = object::FIRST_FREE_KIND + 5;
const STRING_KIND: u16 = STRING | 1;
const SYMBOL_KIND: u16 = SYMBOL | 1;
/// The low half of word 0 is twice the number of limbs, plus 1 for a negative value; the limbs follow.
const BIGINT_KIND: u16 = BIGINT | 1;

// A symbol's slots.
const DESCRIPTION: u32 = 0;
const NUMBER: u32 = 1;

/// Properties kept in the object itself.
const INLINE: u8 = 4;

// The store's slots in every object.
const PROTO: u32 = 0;
/// What [`Callable`] the object is, as an int32 below; `undefined` when it cannot be called.
const TAG: u32 = 1;
/// A function's code number; an array's `length`; a map's or set's table, `undefined` while it has none.
const A: u32 = 2;
/// A script function's environment; whether an array's `length` can be written (`undefined` until it cannot); the
/// number of a map's or set's next entry.
const B: u32 = 3;
/// An arrow function's `this`.
const C: u32 = 4;
const FIXED: u32 = 5;

const SCRIPT: i32 = 1;
const SCRIPT_WITH_THIS: i32 = 2;
const NATIVE: i32 = 3;
const TAG_MASK: i32 = 3;

fn pack_tag(tag: i32, realm: u32) -> i32 {
    debug_assert!(tag & !TAG_MASK == 0);
    let shifted = i32::try_from(realm).expect("fewer than 2^29 realms").checked_shl(2).expect("fewer than 2^29 realms");
    shifted | tag
}

struct RealmData {
    regs: [Value; intrinsic::FLOOR],
    globals: Vec<Global>,
}

impl Default for RealmData {
    fn default() -> Self {
        RealmData { regs: [Value::undefined(); intrinsic::FLOOR], globals: Vec::new() }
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
    registers: Box<[Cell<Value>]>,
    top: Cell<usize>,
    pending: Cell<Value>,
    pub(crate) atoms: RefCell<Vec<Value>>,
    /// Well-known symbols (`0..WELL_KNOWN_SYMBOLS`) as direct values, and dynamic symbols (`>= WELL_KNOWN_SYMBOLS`)
    /// as weak cells (`WEAK_CELL_KIND`) or `Value::undefined()` when freed for reuse.
    pub(crate) symbols: RefCell<Vec<Value>>,
    /// Strong roots for dynamic symbols referenced as property keys in live shapes.
    pub(crate) shape_symbols: RefCell<Vec<Value>>,
    /// Strong roots for dynamic symbols handed out as `Key::Symbol` during the current turn.
    pub(crate) turn_symbols: RefCell<Vec<Value>>,
    /// The active realm's globals, swapped in O(1) on realm switch so `global_get`/`global_put` stay a single index.
    globals: RefCell<Vec<Global>>,
    realms: RefCell<Vec<Option<RealmData>>>,
    active_realm: Cell<u32>,
    pub(crate) global_atoms: RefCell<Vec<u32>>,
    pins: RefCell<Vec<Option<Value>>>,
    free_pins: RefCell<Vec<u32>>,
    kept_objects: RefCell<Vec<Value>>,
    pending_cleanups: RefCell<VecDeque<(Value, Value)>>,
}

impl RootSource<Value> for Roots {
    fn visit(&self, visit: &mut dyn FnMut(Value) -> Value) {
        for cell in self.registers[..self.top.get()].iter().chain([&self.pending]) {
            cell.set(visit(cell.get()));
        }
        for atom in self.atoms.borrow_mut().iter_mut().chain(self.symbols.borrow_mut().iter_mut()) {
            *atom = visit(*atom);
        }
        for sym in self.shape_symbols.borrow_mut().iter_mut().chain(self.turn_symbols.borrow_mut().iter_mut()) {
            *sym = visit(*sym);
        }
        for global in self.globals.borrow_mut().iter_mut() {
            global.value = visit(global.value);
            global.setter = visit(global.setter);
            global.lex_value = visit(global.lex_value);
        }
        let active = self.active_realm.get() as usize;
        for (idx, realm) in self.realms.borrow_mut().iter_mut().enumerate() {
            let Some(realm) = realm else { continue };
            if idx != active {
                for reg in &mut realm.regs {
                    *reg = visit(*reg);
                }
                for global in &mut realm.globals {
                    global.value = visit(global.value);
                    global.setter = visit(global.setter);
                    global.lex_value = visit(global.lex_value);
                }
            }
        }
        for pin in self.pins.borrow_mut().iter_mut() {
            if let Some(value) = pin {
                *value = visit(*value);
            }
        }
        for kept in self.kept_objects.borrow_mut().iter_mut() {
            *kept = visit(*kept);
        }
        for (reg, held) in self.pending_cleanups.borrow_mut().iter_mut() {
            *reg = visit(*reg);
            *held = visit(*held);
        }
    }
}

pub struct HeapStore {
    heap: Heap<Value>,
    shapes: RefCell<ShapeTable>,
    roots: Rc<Roots>,
    atom_numbers: RefCell<HashMap<Box<[u16]>, u32>>,
    pinned_atoms: RefCell<HashSet<u32>>,
    free_atoms: RefCell<Vec<u32>>,
    free_symbols: RefCell<Vec<u32>>,
    rooted_shape_symbols: RefCell<HashSet<u32>>,
    turn_symbol_ids: RefCell<HashSet<u32>>,
    last_swept_major: Cell<u64>,
    last_swept_shapes: Cell<usize>,
    last_swept_atoms: Cell<usize>,
    last_swept_symbols: Cell<usize>,
    global_numbers: RefCell<HashMap<u32, u32>>,
    stamp: Cell<u64>,
    walked: Rc<Cell<u64>>,
    seed: Seed,
    /// The last `object::identity` given.
    identity: Cell<u32>,
    /// The most places a table may have.
    table_most: u32,
}

fn oom(_: sg_heap::OutOfMemory) -> OutOfMemory {
    OutOfMemory
}

fn property_key(key: Key) -> PropertyKey {
    match key {
        Key::Index(i) => PropertyKey::index(i).expect("an index is below 2^32 - 1"),
        Key::Name(atom) => PropertyKey::string(atom),
        Key::Symbol(number) => PropertyKey::symbol(number),
        Key::Private(number) => PropertyKey::private(number),
    }
}

/// A listed key: never a private one.
fn vm_key(key: PropertyKey) -> Key {
    match key.as_index() {
        Some(i) => Key::Index(i),
        None if key.is_symbol() => Key::Symbol(key.number()),
        None => Key::Name(key.number()),
    }
}

const ATTRIBUTES: [(Attrs, Attributes); 4] = [
    (Attrs::WRITABLE, Attributes::WRITABLE),
    (Attrs::ENUMERABLE, Attributes::ENUMERABLE),
    (Attrs::CONFIGURABLE, Attributes::CONFIGURABLE),
    (Attrs::ACCESSOR, Attributes::ACCESSOR),
];

fn attributes(attrs: Attrs) -> Attributes {
    let none = Attributes::DATA.without(Attributes::DATA);
    ATTRIBUTES.iter().filter(|(a, _)| attrs.has(*a)).fold(none, |all, (_, b)| all.with(*b))
}

fn attrs(attributes: Attributes) -> Attrs {
    ATTRIBUTES.iter().filter(|(_, b)| attributes.contains(*b)).fold(Attrs::NONE, |all, (a, _)| all.with(*a))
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
        let roots = Rc::new(Roots {
            registers: (0..registers).map(|_| Cell::new(Value::undefined())).collect(),
            top: Cell::new(0),
            pending: Cell::new(Value::undefined()),
            atoms: RefCell::default(),
            symbols: RefCell::default(),
            shape_symbols: RefCell::default(),
            turn_symbols: RefCell::default(),
            globals: RefCell::default(),
            realms: RefCell::new(vec![Some(RealmData::default())]),
            active_realm: Cell::new(0),
            global_atoms: RefCell::default(),
            pins: RefCell::default(),
            free_pins: RefCell::default(),
            kept_objects: RefCell::default(),
            pending_cleanups: RefCell::default(),
        });
        let heap = Heap::new(Config { stress, max_old_bytes: 1 << 30, ..Config::default() });
        heap.set_root_source(roots.clone());
        let store = HeapStore {
            heap,
            shapes: RefCell::new(ShapeTable::new()),
            roots,
            atom_numbers: RefCell::default(),
            pinned_atoms: RefCell::default(),
            free_atoms: RefCell::default(),
            free_symbols: RefCell::default(),
            rooted_shape_symbols: RefCell::default(),
            turn_symbol_ids: RefCell::default(),
            last_swept_major: Cell::new(0),
            last_swept_shapes: Cell::new(0),
            last_swept_atoms: Cell::new(0),
            last_swept_symbols: Cell::new(0),
            global_numbers: RefCell::default(),
            stamp: Cell::new(0),
            walked: Rc::default(),
            seed: Seed::new(seed),
            identity: Cell::new(0),
            table_most: Room::MOST,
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
    fn fixed(&self, object: Value, index: u32) -> Value {
        let shapes = self.shapes.borrow();
        self.with(object, |scope, object| object::extra(scope, &shapes, object, index))
    }

    fn set_fixed(&self, object: Value, index: u32, value: Value) {
        let shapes = self.shapes.borrow();
        self.with(object, |scope, object| {
            let value = handle(scope, value);
            object::set_extra(scope, &shapes, object, index, value);
        });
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
        let shapes = self.shapes.borrow();
        let raw = self.with(object, |scope, obj| {
            let slots = scope.slots(obj);
            let inline = u32::from(shapes.inline_slots(object::shape(scope, obj)));
            // `object::extra` starts at `inline + 2` (after inline properties, overflow, and elements slots).
            let extra_index = FIXED;
            if slots > inline + 2 + extra_index {
                object::extra(scope, &shapes, obj, extra_index)
            } else {
                Value::int32(0)
            }
        });
        raw.as_int32().unwrap_or(0) as u32
    }

    /// The `(realm, atom)` of `key` when it names a global: a name, on a global object.
    fn global_atom(&self, object: Value, key: Key) -> Option<(u32, u32)> {
        match key {
            Key::Name(atom) if self.class(object) == Class::Global => Some((self.global_realm(object), atom)),
            _ => None,
        }
    }

    fn is_array_length(&self, object: Value, key: Key) -> bool {
        key == names::LENGTH && self.class(object) == Class::Array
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
            sg_value::Kind::Object => seed.word(object::identity(scope, key, identity).into()),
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
        for (i, four) in (1..).zip(units.chunks(4)) {
            let word = four.iter().rev().fold(0, |word, &unit| word << 16 | u64::from(unit));
            scope.set_data(string, i, word);
        }
        Ok(scope.get(string))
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
        let bigint = self.new_bigint(negative, limbs)?;
        let mut atoms = self.roots.atoms.borrow_mut();
        let atom = if let Some(slot) = self.free_atoms.borrow_mut().pop() {
            debug_assert!(atoms[slot as usize].is_undefined());
            atoms[slot as usize] = bigint;
            slot
        } else {
            let slot = u32::try_from(atoms.len()).map_err(|_| OutOfMemory)?;
            atoms.push(bigint);
            slot
        };
        self.pinned_atoms.borrow_mut().insert(atom);
        Ok(atom)
    }

    fn new_symbol(&self, description: &Cell<Value>) -> Result<Value, OutOfMemory> {
        let recycled = self.free_symbols.borrow().last().copied();
        let number = match recycled {
            Some(n) => n,
            None => u32::try_from(self.roots.symbols.borrow().len()).map_err(|_| OutOfMemory)?,
        };
        let scope = self.heap.scope();
        let description = handle(&scope, description.get());
        let symbol = scope.alloc(SYMBOL_KIND, 2).map_err(oom)?;
        scope.store(symbol, DESCRIPTION, description);
        scope.store(symbol, NUMBER, handle(&scope, Value::int32(number as i32)));
        let entry = if (number as usize) < WELL_KNOWN_SYMBOLS {
            scope.get(symbol)
        } else {
            let cell = scope.alloc_weak(WEAK_CELL_KIND, 0, false).map_err(oom)?;
            scope.store(cell, 0, symbol);
            scope.get(cell)
        };
        let mut symbols = self.roots.symbols.borrow_mut();
        if recycled.is_some() {
            let popped = self.free_symbols.borrow_mut().pop().expect("recycled slot still present");
            debug_assert_eq!(popped, number);
            debug_assert!(symbols[number as usize].is_undefined());
            symbols[number as usize] = entry;
        } else {
            debug_assert_eq!(symbols.len(), number as usize);
            symbols.push(entry);
        }
        Ok(scope.get(symbol))
    }

    fn symbol_key(&self, symbol: Value) -> Key {
        assert_eq!(self.heap.kind_of(symbol), Some(SYMBOL_KIND), "not a symbol");
        let number = self.heap.read_slot(symbol, NUMBER).and_then(|n| n.as_int32()).expect("a symbol's number") as u32;
        self.record_turn_symbol(number, symbol);
        Key::Symbol(number)
    }

    fn key_symbol(&self, key: Key) -> Value {
        let Key::Symbol(number) = key else { panic!("not a symbol's key") };
        self.symbol_value(number)
    }

    fn symbol_description(&self, symbol: Value) -> Value {
        assert_eq!(self.heap.kind_of(symbol), Some(SYMBOL_KIND), "not a symbol");
        self.heap.read_slot(symbol, DESCRIPTION).expect("a symbol's description")
    }

    fn intern(&self, units: &[u16]) -> Result<u32, OutOfMemory> {
        if let Some(&atom) = self.atom_numbers.borrow().get(units) {
            return Ok(atom);
        }
        let string = self.new_string(units)?;
        let mut atoms = self.roots.atoms.borrow_mut();
        let atom = if let Some(slot) = self.free_atoms.borrow_mut().pop() {
            debug_assert!(atoms[slot as usize].is_undefined());
            atoms[slot as usize] = string;
            slot
        } else {
            let slot = u32::try_from(atoms.len()).map_err(|_| OutOfMemory)?;
            atoms.push(string);
            slot
        };
        self.atom_numbers.borrow_mut().insert(units.into(), atom);
        Ok(atom)
    }

    fn pin_atom(&self, atom: u32) {
        self.pin_atom_impl(atom);
    }

    fn sweep_metadata(&self) {
        self.sweep_metadata_at_turn_end();
    }

    fn atom(&self, atom: u32) -> Value {
        let value = self.roots.atoms.borrow()[atom as usize];
        debug_assert!(!value.is_undefined(), "reading swept atom {atom}");
        value
    }

    fn new_env(&self, outer: &Cell<Value>, slots: u16) -> Result<Value, OutOfMemory> {
        let scope = self.heap.scope();
        let outer = self.env_of(&scope, handle(&scope, outer.get()));
        self.allocate_env(&scope, outer, slots.into())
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

    fn env_get(&self, env: Value, depth: u8, slot: u16) -> Value {
        self.with(env, |scope, env| {
            let at = self.env_at(scope, env, depth);
            scope.peek(at, u32::from(slot) + 1)
        })
    }

    fn env_set(&self, env: Value, depth: u8, slot: u16, value: Value) {
        self.with(env, |scope, env| {
            let at = self.env_at(scope, env, depth);
            scope.store(at, u32::from(slot) + 1, handle(scope, value));
        });
    }

    fn new_function(
        &self,
        code: u32,
        env: &Cell<Value>,
        this: Option<&Cell<Value>>,
        proto: &Cell<Value>,
    ) -> Result<Value, OutOfMemory> {
        let scope = self.heap.scope();
        let env = self.env_of(&scope, handle(&scope, env.get()));
        let this = this.map(|this| handle(&scope, this.get()));
        let proto = handle(&scope, proto.get());
        let function = self.object(&scope, proto, Class::Function, 0)?;
        let shapes = self.shapes.borrow();
        let tag = pack_tag(if this.is_some() { SCRIPT_WITH_THIS } else { SCRIPT }, self.roots.active_realm.get());
        object::set_extra(&scope, &shapes, function, TAG, handle(&scope, Value::int32(tag)));
        object::set_extra(&scope, &shapes, function, A, handle(&scope, Value::int32(code as i32)));
        object::set_extra(&scope, &shapes, function, B, env);
        if let Some(this) = this {
            object::set_extra(&scope, &shapes, function, C, this);
        }
        Ok(scope.get(function))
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
        if Word::kind(object) != Kind::Object || self.heap.kind_of(object) != Some(object::OBJECT_KIND) {
            return None;
        }
        let shapes = self.shapes.borrow();
        self.with(object, |scope, object| {
            let raw = object::extra(scope, &shapes, object, TAG).as_int32()?;
            let code = object::extra(scope, &shapes, object, A).as_int32().expect("a function's code") as u32;
            Some(match raw & TAG_MASK {
                NATIVE => Callable::Native(code),
                SCRIPT => Callable::Script { code, realm: (raw >> 2) as u16, this: None },
                _ => Callable::Script {
                    code,
                    realm: (raw >> 2) as u16,
                    this: Some(object::extra(scope, &shapes, object, C)),
                },
            })
        })
    }

    fn new_object(&self, proto: &Cell<Value>, class: Class, slots: u8) -> Result<Value, OutOfMemory> {
        let scope = self.heap.scope();
        let proto = handle(&scope, proto.get());
        let object = self.object(&scope, proto, class, slots)?;
        Ok(scope.get(object))
    }

    fn class(&self, object: Value) -> Class {
        self.with(object, |scope, object| self.class_of(scope, object))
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
        self.set_fixed(object, PROTO, proto);
    }

    fn extensible(&self, object: Value) -> bool {
        let shapes = self.shapes.borrow();
        self.with(object, |scope, object| shapes.is_extensible(object::shape(scope, object)))
    }

    fn prevent_extensions(&self, object: Value) {
        let mut shapes = self.shapes.borrow_mut();
        self.with(object, |scope, object| {
            let next = shapes.prevent_extensions(object::shape(scope, object));
            object::set_shape(scope, object, next);
        });
    }

    fn own(&self, object: Value, key: Key) -> Option<Own<Value>> {
        if let Some((realm, atom)) = self.global_atom(object, key) {
            let number = *self.global_numbers.borrow().get(&atom)?;
            return self.with_realm_globals(realm, |globals| {
                let g = globals.get(number as usize)?;
                g.present.then_some(Own { attrs: g.attrs, value: g.value, setter: g.setter })
            })?;
        }
        if self.is_array_length(object, key) {
            let attrs = if self.length_writable(object) { Attrs::WRITABLE } else { Attrs::NONE };
            return Some(Own { attrs, value: self.fixed(object, A), setter: Value::undefined() });
        }
        let shapes = self.shapes.borrow();
        let own = self.with(object, |scope, object| object::get(scope, &shapes, object, property_key(key)))?;
        Some(Own { attrs: attrs(own.attributes), value: own.value, setter: own.setter })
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
        self.cover_index(object, key);
        Ok(())
    }

    fn put(&self, object: Value, key: Key, value: Value) {
        if let Some((realm, atom)) = self.global_atom(object, key) {
            let number = self.global(atom) as usize;
            self.with_realm_globals_mut(realm, |globals| {
                if let Some(g) = globals.get_mut(number) {
                    g.value = value;
                }
            });
            return;
        }
        let shapes = self.shapes.borrow();
        self.with(object, |scope, object| {
            let value = handle(scope, value);
            object::put(scope, &shapes, object, property_key(key), value);
        });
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
    fn read_bytes<const N: usize>(&self, bytes: Value, at: u64) -> Option<[u8; N]> {
        self.heap.read_bytes(bytes, at)
    }

    #[inline]
    fn write_bytes<const N: usize>(&self, bytes: Value, at: u64, value: [u8; N]) -> bool {
        self.heap.write_bytes(bytes, at, value)
    }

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
        let mut globals = self.roots.globals.borrow_mut();
        let Some(g) = globals.get_mut(global as usize) else { return false };
        if g.lex_state != 0 {
            if g.lex_state == 1 && g.lex_value.kind() != sg_value::Kind::Hole {
                g.lex_value = value;
                return true;
            }
            return false;
        }
        let plain = g.present && !g.attrs.accessor() && g.attrs.writable();
        if plain {
            g.value = value;
        }
        plain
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

    fn new_realm(&self) -> u32 {
        let mut realms = self.roots.realms.borrow_mut();
        let id = u32::from(u16::try_from(realms.len()).expect("fewer than 65536 realms"));
        realms.push(Some(RealmData::default()));
        id
    }

    fn switch_realm(&self, realm: u32) {
        let current = self.roots.active_realm.get();
        if current == realm {
            return;
        }
        let mut realms = self.roots.realms.borrow_mut();
        let mut active_globals = self.roots.globals.borrow_mut();
        let regs = &self.roots.registers;
        if let Some(slot) = realms[current as usize].as_mut() {
            for i in 0..intrinsic::FLOOR {
                if !is_agent_register(i) {
                    slot.regs[i] = regs[i].get();
                }
            }
            std::mem::swap(&mut *active_globals, &mut slot.globals);
        }
        let target = realms.get_mut(realm as usize).and_then(|r| r.as_mut()).expect("a live realm");
        for i in 0..intrinsic::FLOOR {
            if !is_agent_register(i) {
                regs[i].set(target.regs[i]);
                target.regs[i] = Value::undefined();
            }
        }
        std::mem::swap(&mut *active_globals, &mut target.globals);
        self.roots.active_realm.set(realm);
    }

    fn drop_realm(&self, realm: u32) {
        let mut realms = self.roots.realms.borrow_mut();
        assert!(realm != 0 && realm != self.roots.active_realm.get(), "cannot drop the main or active realm");
        assert!(realms.get_mut(realm as usize).and_then(Option::take).is_some(), "a live realm");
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
    fn pop_pending_cleanup(&self) -> Option<(Value, Value)> { self.pop_pending_cleanup_impl() }
}
