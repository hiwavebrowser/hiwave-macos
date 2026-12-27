//! A [`Store`] in safe code, with a collector that moves every object.
//!
//! An object's address is a number that is never used twice: each collection renumbers the live objects above every
//! address given out before. Using a value the collector did not rewrite is therefore caught, not wrong.
//!
//! Properties are kept in a list per object, with no shapes: this is the object model's stand-in as well as the
//! heap's, and it is here to be right, not fast.
mod realm;
mod weak;

use crate::store::{names, Attrs, BytesInfo, Callable, Class, Cursor, Key, Kind, OutOfMemory, Own, Put, Room, Store, Word, MOST_BYTES};
use realm::{Global, RealmData};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::rc::Rc;
use weak::{WeakCellData, WeakMapData, WeakSetData};

/// The NaN-boxing of SG1 section 3.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Value(u64);

const PAYLOAD: u64 = (1 << 48) - 1;
const fn tagged(tag: u64, payload: u64) -> Value {
    Value(tag << 48 | payload)
}

impl Word for Value {
    fn from_f64(d: f64) -> Self {
        Value(if d.is_nan() { 0x7FF8_0000_0000_0000 } else { d.to_bits() })
    }
    #[inline(always)]
    fn int32(i: i32) -> Self {
        tagged(0xFFF1, i as u32 as u64)
    }
    fn undefined() -> Self {
        tagged(0xFFF2, 0)
    }
    fn null() -> Self {
        tagged(0xFFF3, 0)
    }
    fn bool(b: bool) -> Self {
        tagged(0xFFF4, b.into())
    }
    fn hole() -> Self {
        tagged(0xFFF5, 0)
    }
    fn bits(self) -> u64 {
        self.0
    }
    #[inline(always)]
    fn kind(self) -> Kind {
        match self.0 >> 48 {
            0xFFF1 => Kind::Int32,
            0xFFF2 => Kind::Undefined,
            0xFFF3 => Kind::Null,
            0xFFF4 => Kind::Bool,
            0xFFF5 => Kind::Hole,
            0xFFFA => Kind::String,
            0xFFFB => Kind::Symbol,
            0xFFFC => Kind::BigInt,
            0xFFFD => Kind::Object,
            _ => Kind::Double,
        }
    }
    #[inline(always)]
    fn as_int32(self) -> Option<i32> {
        (self.0 >> 48 == 0xFFF1).then_some(self.0 as u32 as i32)
    }
    #[inline(always)]
    fn as_f64(self) -> Option<f64> {
        (self.0 < 0xFFF1 << 48).then(|| f64::from_bits(self.0))
    }
    fn as_bool(self) -> Option<bool> {
        (self.0 >> 48 == 0xFFF4).then_some(self.0 & 1 == 1)
    }
}

struct Prop {
    key: Key,
    attrs: Attrs,
    /// The value, or the getter.
    value: Value,
    setter: Value,
}

enum Code {
    None,
    Script { code: u32, env: Value, this: Option<Value>, realm: u32 },
    Native { native: u32, realm: u32 },
}

/// What two keys of a table have in common when they are the same.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum SameKey {
    Text(Rc<[u16]>),
    Symbol(u32),
    BigInt(bool, Rc<[u64]>),
    /// An object, by its `identity`.
    Object(u64),
    /// Any other value, by the bits of its one form.
    Bits(u64),
}

/// A map's or set's entries, by their numbers: a deleted one is simply not there any more.
struct Table {
    entries: BTreeMap<u64, (Value, Value)>,
    numbers: HashMap<SameKey, u64>,
    /// The number of the next entry.
    next: u64,
    /// The room a table with places would have, for when it is full. `live` is not kept here.
    room: Room,
}

impl Table {
    fn room(&self) -> Room {
        Room { live: self.entries.len() as u32, ..self.room }
    }
}

struct Obj {
    /// A number no other object has or had; unlike the address it never changes.
    identity: u64,
    proto: Value,
    class: Class,
    extensible: bool,
    /// Indices from 0 with the attributes an assignment gives; a hole is a missing one.
    elements: Vec<Value>,
    /// Every other property, in the order added.
    props: Vec<Prop>,
    slots: Vec<Value>,
    table: Option<Box<Table>>,
    weak_map: Option<Box<WeakMapData>>,
    weak_set: Option<Box<WeakSetData>>,
    host_data: Option<Box<dyn Any>>,
    code: Code,
    /// An array's `length` and whether it can be written.
    length: u32,
    length_writable: bool,
}

impl Obj {
    /// Whether an index is kept among the other properties.
    fn lists_an_index(&self) -> bool {
        self.props.iter().any(|p| matches!(p.key, Key::Index(_)))
    }
}

#[derive(Default)]
struct Bytes {
    data: Vec<u8>,
    maximum: Option<u64>,
    detached: bool,
}

impl Bytes {
    /// Where `count` bytes from `at` are.
    fn span(&self, at: u64, count: u64) -> Option<std::ops::Range<usize>> {
        let end = at.checked_add(count).filter(|&end| end <= self.data.len() as u64)?;
        Some(at as usize..end as usize)
    }

    /// Makes them this long, with no more memory than that takes.
    fn set_length(&mut self, length: u64) {
        let length = length as usize;
        self.data.reserve_exact(length.saturating_sub(self.data.len()));
        self.data.resize(length, 0);
        self.data.shrink_to_fit();
    }
}

/// The most bytes in all. And how much all maximums may come to: they take no memory here, but where
/// each has its addresses set aside these run out, and a program can see it.
const ALL_BYTES: u64 = 4 << 30;
const ALL_MAXIMUMS: u64 = 1 << 40;

enum Object {
    String(Rc<[u16]>),
    BigInt { negative: bool, limbs: Rc<[u64]> },
    /// Its place in `Heap::symbols`, and the string it was made with or `undefined`.
    Symbol { number: u32, description: Value },
    Env { outer: Value, slots: Box<[Value]> },
    Obj(Box<Obj>),
    Bytes(Bytes),
    WeakCell(WeakCellData),
    /// Taken by the collector.
    Moved,
}

#[derive(Default)]
struct Heap {
    objects: Vec<Object>,
    /// The address of `objects[0]`.
    base: u64,
    atoms: Vec<Value>,
    /// Every symbol ever made, by its number: none is freed, so a key keeps meaning the same symbol.
    symbols: Vec<Value>,
    atom_numbers: HashMap<Rc<[u16]>, u32>,
    realms: Vec<Option<RealmData>>,
    active_realm: u32,
    global_atoms: Vec<u32>,
    global_numbers: HashMap<u32, u32>,
    stamp: u64,
    allocations: u64,
    collections: u64,
    /// Collect when there are this many objects.
    limit: usize,
    /// The bytes of all [`Bytes`], with the garbage there is since the last collection, and how many there may be before
    /// the next.
    bytes: u64,
    bytes_limit: u64,
    /// The maximums of all [`Bytes`], counted in the same way.
    maximums: u64,
    /// Persistent host handles kept rooted across collections until unpinned.
    pins: Vec<Option<Value>>,
    free_pins: Vec<u32>,
    kept_objects: Vec<Value>,
    pending_cleanups: VecDeque<(Value, Value)>,
    dead_host: Vec<Box<dyn Any>>,
}

pub struct Model {
    registers: Box<[Cell<Value>]>,
    top: Cell<usize>,
    pending: Cell<Value>,
    heap: RefCell<Heap>,
    stress: u32,
    /// Objects made so far: the next one's `identity`.
    made: Cell<u64>,
    table_most: u32,
    /// How many closures of `with_string` and `with_bigint` are running: none may allocate, though here it would do no harm.
    lent: Cell<u32>,
    /// Whether `put_element` ever does it.
    puts_elements: Cell<bool>,
    /// Whether `with_elements` answers.
    lends_elements: Cell<bool>,
    lookups: Cell<u64>,
}

impl Model {
    /// `stress`: collect before every Nth allocation; 0 is only when the heap has grown.
    pub fn new(registers: usize, stress: u32) -> Self {
        let model = Model {
            registers: (0..registers).map(|_| Cell::new(Value::undefined())).collect(),
            top: Cell::new(0),
            pending: Cell::new(Value::undefined()),
            heap: RefCell::new(Heap {
                realms: vec![Some(RealmData::default())],
                limit: 1 << 16,
                bytes_limit: 1 << 26,
                ..Heap::default()
            }),
            stress,
            made: Cell::new(0),
            table_most: Room::MOST,
            lent: Cell::new(0),
            puts_elements: Cell::new(false),
            lends_elements: Cell::new(false),
            lookups: Cell::new(0),
        };
        for (i, text) in names::TEXTS.iter().enumerate() {
            let atom = model.intern(&text.encode_utf16().collect::<Vec<_>>()).expect("an empty heap has room");
            assert_eq!(atom as usize, i);
        }
        model
    }

    /// Lets no table have more than `most` places (a power of two), so that a test can fill one.
    pub fn with_table_most(self, most: u32) -> Self {
        Model { table_most: most, ..self }
    }

    /// Lets `put_element` do what its contract allows. It is off at first, so that a test can run a program both ways.
    pub fn put_elements(&self, puts: bool) {
        self.puts_elements.set(puts);
    }

    pub fn collections(&self) -> u64 {
        self.heap.borrow().collections
    }

    pub fn allocations(&self) -> u64 {
        self.heap.borrow().allocations
    }

    pub fn live(&self) -> usize {
        self.heap.borrow().objects.len()
    }

    /// Whether the store lends the rows of elements, or leaves every caller the general way. It does not to begin with.
    pub fn lend_elements(&self, lends: bool) {
        self.lends_elements.set(lends);
    }

    /// How many times an object was asked for a property of its own.
    pub fn lookups(&self) -> u64 {
        self.lookups.get()
    }

    fn collect(&self) {
        let mut heap = self.heap.borrow_mut();
        let heap = &mut *heap;
        let mut old = std::mem::take(&mut heap.objects);
        let old_base = heap.base;
        heap.base += old.len() as u64;
        heap.collections += 1;
        let mut moved: Vec<Option<u64>> = vec![None; old.len()];
        let mut new: Vec<Object> = Vec::new();
        let base = heap.base;
        let mut forward = |v: Value, new: &mut Vec<Object>| {
            if !matches!(v.kind(), Kind::String | Kind::Symbol | Kind::BigInt | Kind::Object) {
                return v;
            }
            let i = index(v, old_base, old.len());
            let to = *moved[i].get_or_insert_with(|| {
                new.push(std::mem::replace(&mut old[i], Object::Moved));
                base + new.len() as u64 - 1
            });
            Value(v.0 & !PAYLOAD | to)
        };
        for cell in self.registers[..self.top.get()].iter().chain([&self.pending]) {
            cell.set(forward(cell.get(), &mut new));
        }
        for v in heap.atoms.iter_mut().chain(&mut heap.symbols) {
            *v = forward(*v, &mut new);
        }
        let active = heap.active_realm as usize;
        for (idx, realm) in heap.realms.iter_mut().enumerate() {
            let Some(realm) = realm else { continue };
            if idx != active {
                for r in &mut realm.regs {
                    *r = forward(*r, &mut new);
                }
            }
            for g in &mut realm.globals {
                g.value = forward(g.value, &mut new);
                g.setter = forward(g.setter, &mut new);
            }
        }
        for pin in &mut heap.pins {
            if let Some(v) = pin {
                *v = forward(*v, &mut new);
            }
        }
        for kept in &mut heap.kept_objects {
            *kept = forward(*kept, &mut new);
        }
        for (reg, held) in &mut heap.pending_cleanups {
            *reg = forward(*reg, &mut new);
            *held = forward(*held, &mut new);
        }
        let mut scanned = 0;
        while scanned < new.len() {
            let mut object = std::mem::replace(&mut new[scanned], Object::Moved);
            match &mut object {
                Object::Env { outer, slots } => {
                    *outer = forward(*outer, &mut new);
                    slots.iter_mut().for_each(|v| *v = forward(*v, &mut new));
                }
                Object::Obj(o) => {
                    o.proto = forward(o.proto, &mut new);
                    o.elements.iter_mut().chain(&mut o.slots).for_each(|v| *v = forward(*v, &mut new));
                    for p in &mut o.props {
                        p.value = forward(p.value, &mut new);
                        p.setter = forward(p.setter, &mut new);
                    }
                    if let Some(table) = &mut o.table {
                        for (key, value) in table.entries.values_mut() {
                            (*key, *value) = (forward(*key, &mut new), forward(*value, &mut new));
                        }
                    }
                    if let Code::Script { env, this, .. } = &mut o.code {
                        *env = forward(*env, &mut new);
                        *this = this.map(|v| forward(v, &mut new));
                    }
                }
                Object::Symbol { description, .. } => *description = forward(*description, &mut new),
                Object::WeakCell(c) => {
                    c.registry = forward(c.registry, &mut new);
                    c.held = forward(c.held, &mut new);
                }
                Object::String(_) | Object::BigInt { .. } | Object::Bytes(_) | Object::Moved => {}
            }
            new[scanned] = object;
            scanned += 1;
        }
        weak::finish_weak_collect(heap, &mut old, old_base, &mut moved, &mut new, &mut scanned);
        heap.limit = (new.len() * 2).max(1 << 16);
        let pieces = || new.iter().filter_map(|object| if let Object::Bytes(bytes) = object { Some(bytes) } else { None });
        heap.bytes = pieces().map(|bytes| bytes.data.len() as u64).sum();
        heap.maximums = pieces().filter_map(|bytes| bytes.maximum).fold(0, u64::saturating_add);
        heap.objects = new;
    }

    /// Makes room, collecting if it is time to. `make` runs after that, so it reads its cells' new values.
    fn alloc(&self, tag: u64, make: impl FnOnce(&Heap) -> Object) -> Result<Value, OutOfMemory> {
        debug_assert_eq!(self.lent.get(), 0, "an allocation while a string or a bigint is lent");
        let due = {
            let mut heap = self.heap.borrow_mut();
            heap.allocations += 1;
            self.stress > 0 && heap.allocations % u64::from(self.stress) == 0 || heap.objects.len() >= heap.limit
        };
        if due {
            self.collect();
        }
        let mut heap = self.heap.borrow_mut();
        if heap.objects.len() >= 1 << 26 {
            return Err(OutOfMemory);
        }
        let object = make(&heap);
        let address = heap.base + heap.objects.len() as u64;
        heap.objects.push(object);
        Ok(tagged(tag, address))
    }

    /// Whether there is room for `more` bytes, and for `maximum` more in all maximums. Collects if it is time to. The
    /// caller counts what it made, once it is there: a collection on the way counts again what there is.
    fn room_for_bytes(&self, more: u64, maximum: u64) -> Result<(), OutOfMemory> {
        let due = {
            let heap = self.heap.borrow();
            heap.bytes.saturating_add(more) > heap.bytes_limit || heap.maximums.saturating_add(maximum) > ALL_MAXIMUMS
        };
        if due {
            self.collect();
        }
        let mut heap = self.heap.borrow_mut();
        let all = heap.bytes.saturating_add(more);
        let maximums = heap.maximums.saturating_add(maximum);
        if all > ALL_BYTES || maximums > ALL_MAXIMUMS {
            return Err(OutOfMemory);
        }
        if due {
            heap.bytes_limit = (all * 2).clamp(1 << 26, ALL_BYTES);
        }
        Ok(())
    }

    /// For a method that may allocate in another store: whoever keeps a value across it without a root is found here.
    fn collect_if_stressed(&self) {
        debug_assert_eq!(self.lent.get(), 0, "an allocation while a string or a bigint is lent");
        if self.stress > 0 {
            self.collect();
        }
    }

    fn object(&self, proto: Value, class: Class, slots: u8, code: Code) -> Object {
        let table = || Box::new(Table { entries: BTreeMap::new(), numbers: HashMap::new(), next: 0, room: Room::NONE });
        self.made.set(self.made.get() + 1);
        Object::Obj(Box::new(Obj {
            identity: self.made.get(),
            proto,
            class,
            extensible: true,
            elements: Vec::new(),
            props: Vec::new(),
            slots: vec![Value::undefined(); slots.into()],
            table: matches!(class, Class::Map | Class::Set).then(table),
            weak_map: None,
            weak_set: None,
            host_data: None,
            code,
            length: 0,
            length_writable: true,
        }))
    }
}

fn index(v: Value, base: u64, len: usize) -> usize {
    let address = v.0 & PAYLOAD;
    assert!(address >= base, "a stale value: the object at {address} moved when the heap was renumbered from {base}");
    let i = (address - base) as usize;
    assert!(i < len, "no object at {address}");
    i
}

impl Heap {
    fn object(&self, v: Value) -> &Object {
        &self.objects[index(v, self.base, self.objects.len())]
    }

    fn obj(&self, v: Value) -> &Obj {
        match self.object(v) {
            Object::Obj(o) => o,
            _ => panic!("not an object"),
        }
    }

    fn obj_mut(&mut self, v: Value) -> &mut Obj {
        let i = index(v, self.base, self.objects.len());
        match &mut self.objects[i] {
            Object::Obj(o) => o,
            _ => panic!("not an object"),
        }
    }

    fn bytes(&self, v: Value) -> &Bytes {
        match self.object(v) {
            Object::Bytes(bytes) => bytes,
            _ => panic!("not bytes"),
        }
    }

    /// Some bytes had this length and maximum, and now have those.
    fn count_bytes(&mut self, had: (u64, Option<u64>), have: (u64, Option<u64>)) {
        self.bytes = self.bytes.saturating_sub(had.0).saturating_add(have.0);
        self.maximums = self.maximums.saturating_sub(had.1.unwrap_or(0)).saturating_add(have.1.unwrap_or(0));
    }

    fn bytes_mut(&mut self, v: Value) -> &mut Bytes {
        let i = index(v, self.base, self.objects.len());
        match &mut self.objects[i] {
            Object::Bytes(bytes) => bytes,
            _ => panic!("not bytes"),
        }
    }

    fn table(&self, v: Value) -> &Table {
        self.obj(v).table.as_ref().expect("a map or a set")
    }

    fn table_mut(&mut self, v: Value) -> &mut Table {
        self.obj_mut(v).table.as_mut().expect("a map or a set")
    }

    fn same_key(&self, key: Value) -> SameKey {
        match key.kind() {
            Kind::String => match self.object(key) {
                Object::String(units) => SameKey::Text(units.clone()),
                _ => panic!("not a string"),
            },
            Kind::Symbol => match self.object(key) {
                Object::Symbol { number, .. } => SameKey::Symbol(*number),
                _ => panic!("not a symbol"),
            },
            Kind::Object => SameKey::Object(self.obj(key).identity),
            Kind::BigInt => match self.object(key) {
                Object::BigInt { negative, limbs } => SameKey::BigInt(*negative, limbs.clone()),
                _ => panic!("not a bigint"),
            },
            Kind::Double | Kind::Int32 | Kind::Undefined | Kind::Null | Kind::Bool | Kind::Hole => SameKey::Bits(as_key(key).bits()),
        }
    }

    /// The environment `v` holds or stands for.
    fn env(&self, v: Value) -> Value {
        match v.kind() {
            Kind::Object => match self.object(v) {
                Object::Obj(o) => match o.code {
                    Code::Script { env, .. } => env,
                    _ => panic!("not an environment"),
                },
                _ => v,
            },
            _ => v,
        }
    }

    fn env_at(&self, env: Value, depth: u8) -> Value {
        (0..depth).fold(self.env(env), |env, _| match self.object(env) {
            Object::Env { outer, .. } => *outer,
            _ => panic!("not an environment"),
        })
    }

    /// Whether an assignment gives this object, which has no element `index`, a new plain one and does nothing else.
    fn takes_new_element(&self, o: &Obj, index: u32) -> bool {
        let fits = index < o.length || index == o.length && o.length_writable && index != u32::MAX;
        // How far past the last element a new one may be.
        let near = index as usize <= o.elements.len() + 1024;
        if o.class != Class::Array || !o.extensible || !fits || !near || o.lists_an_index() {
            return false;
        }
        let mut proto = o.proto;
        while proto.kind() == Kind::Object {
            let p = self.obj(proto);
            if !p.class.stores_its_indices() || !p.elements.is_empty() || p.lists_an_index() {
                return false;
            }
            proto = p.proto;
        }
        true
    }

    fn define(&mut self, object: Value, key: Key, attrs: Attrs, value: Value, setter: Value) {
        if let Some((realm, _)) = self.global_of(self.obj(object), key) {
            let Key::Name(atom) = key else { unreachable!() };
            let g = self.global_number(atom) as usize;
            self.stamp += 1;
            let stamp = self.stamp;
            if let Some(g) = self.ensure_global(realm, g) {
                if !g.present {
                    g.stamp = stamp;
                }
                (g.present, g.attrs, g.value, g.setter) = (true, attrs, value, setter);
            }
            return;
        }
        let o = self.obj_mut(object);
        if let Key::Index(i) = key {
            let i = i as usize;
            let listed = o.props.iter().any(|p| p.key == key);
            if attrs == Attrs::DATA && !listed && i <= o.elements.len() {
                if i == o.elements.len() {
                    o.elements.push(value);
                } else {
                    o.elements[i] = value;
                }
                if o.class == Class::Array {
                    o.length = o.length.max(i as u32 + 1);
                }
                return;
            }
            if i < o.elements.len() {
                o.elements[i] = Value::hole();
            }
            if o.class == Class::Array {
                o.length = o.length.max(i as u32 + 1);
            }
        }
        match o.props.iter_mut().find(|p| p.key == key) {
            Some(p) => (p.attrs, p.value, p.setter) = (attrs, value, setter),
            None => o.props.push(Prop { key, attrs, value, setter }),
        }
    }
}

/// A key as an entry holds it: a number in its one form, where 0 is never negative.
fn as_key(key: Value) -> Value {
    key.as_f64().map_or(key, |d| Value::number(d + 0.0))
}

const STRING: u64 = 0xFFFA;
const SYMBOL: u64 = 0xFFFB;
const BIGINT: u64 = 0xFFFC;
const OBJECT: u64 = 0xFFFD;

impl Store for Model {
    type V = Value;
    const TABLES: bool = true;

    fn registers(&self) -> &[Cell<Value>] {
        &self.registers
    }

    fn set_top(&self, top: usize) {
        debug_assert!(top <= self.registers.len());
        self.top.set(top);
    }

    fn top(&self) -> usize {
        self.top.get()
    }

    fn new_string(&self, units: &[u16]) -> Result<Value, OutOfMemory> {
        self.alloc(STRING, |_| Object::String(units.into()))
    }

    fn with_string<R>(&self, string: Value, f: impl FnOnce(&[u16]) -> R) -> R {
        let units = match self.heap.borrow().object(string) {
            Object::String(units) => units.clone(),
            _ => panic!("not a string"),
        };
        self.lent.set(self.lent.get() + 1);
        let result = f(&units);
        self.lent.set(self.lent.get() - 1);
        result
    }

    fn new_bigint(&self, negative: bool, limbs: &[u64]) -> Result<Value, OutOfMemory> {
        debug_assert!(limbs.last() != Some(&0) && !(negative && limbs.is_empty()), "not in the one form a bigint has");
        self.alloc(BIGINT, |_| Object::BigInt { negative, limbs: limbs.into() })
    }

    fn with_bigint<R>(&self, bigint: Value, f: impl FnOnce(bool, &[u64]) -> R) -> R {
        let (negative, limbs) = match self.heap.borrow().object(bigint) {
            Object::BigInt { negative, limbs } => (*negative, limbs.clone()),
            _ => panic!("not a bigint"),
        };
        self.lent.set(self.lent.get() + 1);
        let result = f(negative, &limbs);
        self.lent.set(self.lent.get() - 1);
        result
    }

    fn keep_bigint(&self, negative: bool, limbs: &[u64]) -> Result<u32, OutOfMemory> {
        let v = self.new_bigint(negative, limbs)?;
        let mut heap = self.heap.borrow_mut();
        heap.atoms.push(v);
        Ok(heap.atoms.len() as u32 - 1)
    }

    fn new_symbol(&self, description: &Cell<Value>) -> Result<Value, OutOfMemory> {
        if self.heap.borrow().symbols.len() >= u32::MAX as usize {
            return Err(OutOfMemory);
        }
        let symbol = self.alloc(SYMBOL, |heap| Object::Symbol { number: heap.symbols.len() as u32, description: description.get() })?;
        self.heap.borrow_mut().symbols.push(symbol);
        Ok(symbol)
    }

    fn symbol_key(&self, symbol: Value) -> Key {
        match self.heap.borrow().object(symbol) {
            Object::Symbol { number, .. } => Key::Symbol(*number),
            _ => panic!("not a symbol"),
        }
    }

    fn key_symbol(&self, key: Key) -> Value {
        match key {
            Key::Symbol(number) => self.heap.borrow().symbols[number as usize],
            _ => panic!("not a symbol's key"),
        }
    }

    fn symbol_description(&self, symbol: Value) -> Value {
        match self.heap.borrow().object(symbol) {
            Object::Symbol { description, .. } => *description,
            _ => panic!("not a symbol"),
        }
    }

    fn intern(&self, units: &[u16]) -> Result<u32, OutOfMemory> {
        if let Some(&atom) = self.heap.borrow().atom_numbers.get(units) {
            return Ok(atom);
        }
        let v = self.new_string(units)?;
        let mut heap = self.heap.borrow_mut();
        heap.atoms.push(v);
        let atom = heap.atoms.len() as u32 - 1;
        heap.atom_numbers.insert(units.into(), atom);
        Ok(atom)
    }

    fn atom(&self, atom: u32) -> Value {
        self.heap.borrow().atoms[atom as usize]
    }

    fn new_env(&self, outer: &Cell<Value>, slots: u16) -> Result<Value, OutOfMemory> {
        self.alloc(OBJECT, |h| Object::Env { outer: h.env(outer.get()), slots: vec![Value::hole(); slots.into()].into() })
    }

    fn copy_env(&self, env: &Cell<Value>) -> Result<Value, OutOfMemory> {
        self.alloc(OBJECT, |h| match h.object(env.get()) {
            Object::Env { outer, slots } => Object::Env { outer: *outer, slots: slots.clone() },
            _ => panic!("not an environment"),
        })
    }

    fn env_get(&self, env: Value, depth: u8, slot: u16) -> Value {
        let heap = self.heap.borrow();
        match heap.object(heap.env_at(env, depth)) {
            Object::Env { slots, .. } => slots[usize::from(slot)],
            _ => panic!("not an environment"),
        }
    }

    fn env_set(&self, env: Value, depth: u8, slot: u16, value: Value) {
        let mut heap = self.heap.borrow_mut();
        let at = heap.env_at(env, depth);
        let i = index(at, heap.base, heap.objects.len());
        match &mut heap.objects[i] {
            Object::Env { slots, .. } => slots[usize::from(slot)] = value,
            _ => panic!("not an environment"),
        }
    }

    fn new_function(&self, code: u32, env: &Cell<Value>, this: Option<&Cell<Value>>, proto: &Cell<Value>) -> Result<Value, OutOfMemory> {
        self.alloc(OBJECT, |h| {
            self.object(proto.get(), Class::Function, 0, Code::Script { code, env: h.env(env.get()), this: this.map(Cell::get), realm: h.active_realm })
        })
    }

    fn new_native_as(&self, native: u32, proto: &Cell<Value>, class: Class, slots: u8) -> Result<Value, OutOfMemory> {
        self.alloc(OBJECT, |h| self.object(proto.get(), class, slots, Code::Native { native, realm: h.active_realm }))
    }

    fn callable(&self, object: Value) -> Option<Callable<Value>> {
        if object.kind() != Kind::Object {
            return None;
        }
        match self.heap.borrow().object(object) {
            Object::Obj(o) => match o.code {
                Code::Script { code, this, realm, .. } => Some(Callable::Script { code, realm: realm as u16, this }),
                Code::Native { native, .. } => Some(Callable::Native(native)),
                Code::None => None,
            },
            _ => None,
        }
    }

    fn new_object(&self, proto: &Cell<Value>, class: Class, slots: u8) -> Result<Value, OutOfMemory> {
        self.alloc(OBJECT, |_| self.object(proto.get(), class, slots, Code::None))
    }

    fn class(&self, object: Value) -> Class {
        self.heap.borrow().obj(object).class
    }

    fn slot(&self, object: Value, slot: u8) -> Value {
        self.heap.borrow().obj(object).slots[usize::from(slot)]
    }

    fn set_slot(&self, object: Value, slot: u8, value: Value) {
        self.heap.borrow_mut().obj_mut(object).slots[usize::from(slot)] = value;
    }

    fn proto(&self, object: Value) -> Value {
        self.heap.borrow().obj(object).proto
    }

    fn set_proto(&self, object: Value, proto: Value) {
        self.heap.borrow_mut().obj_mut(object).proto = proto;
    }

    fn extensible(&self, object: Value) -> bool {
        self.heap.borrow().obj(object).extensible
    }

    fn prevent_extensions(&self, object: Value) {
        self.heap.borrow_mut().obj_mut(object).extensible = false;
    }

    fn own(&self, object: Value, key: Key) -> Option<Own<Value>> {
        self.lookups.set(self.lookups.get() + 1);
        let heap = self.heap.borrow();
        let o = heap.obj(object);
        if let Some((realm, g)) = heap.global_of(o, key) {
            let g = heap.realms.get(realm as usize).and_then(|r| r.as_ref())?.globals.get(g).filter(|g| g.present)?;
            return Some(Own { attrs: g.attrs, value: g.value, setter: g.setter });
        }
        if o.class == Class::Array && key == names::LENGTH {
            let attrs = if o.length_writable { Attrs::WRITABLE } else { Attrs::NONE };
            return Some(Own { attrs, value: Value::number(o.length.into()), setter: Value::undefined() });
        }
        if let Key::Index(i) = key {
            if let Some(&value) = o.elements.get(i as usize).filter(|v| v.kind() != Kind::Hole) {
                return Some(Own { attrs: Attrs::DATA, value, setter: Value::undefined() });
            }
        }
        o.props.iter().find(|p| p.key == key).map(|p| Own { attrs: p.attrs, value: p.value, setter: p.setter })
    }

    fn define_data(&self, object: &Cell<Value>, key: Key, attrs: Attrs, value: &Cell<Value>) -> Result<(), OutOfMemory> {
        debug_assert!(!attrs.accessor());
        self.heap.borrow_mut().define(object.get(), key, attrs, value.get(), Value::undefined());
        Ok(())
    }

    fn define_accessor(&self, object: &Cell<Value>, key: Key, attrs: Attrs, getter: &Cell<Value>, setter: &Cell<Value>) -> Result<(), OutOfMemory> {
        debug_assert!(attrs.accessor());
        self.heap.borrow_mut().define(object.get(), key, attrs, getter.get(), setter.get());
        Ok(())
    }

    fn put(&self, object: Value, key: Key, value: Value) {
        let mut heap = self.heap.borrow_mut();
        if let Some((realm, g)) = heap.global_of(heap.obj(object), key) {
            if let Some(g) = heap.ensure_global(realm, g) {
                g.value = value;
            }
            return;
        }
        let o = heap.obj_mut(object);
        if let Key::Index(i) = key {
            if let Some(slot) = o.elements.get_mut(i as usize).filter(|v| v.kind() != Kind::Hole) {
                *slot = value;
                return;
            }
        }
        o.props.iter_mut().find(|p| p.key == key).expect("put is for a property the object has").value = value;
    }

    fn put_element(&self, object: &Cell<Value>, index: u32, value: &Cell<Value>) -> Result<bool, OutOfMemory> {
        if !self.puts_elements.get() {
            return Ok(false);
        }
        self.collect_if_stressed();
        let mut heap = self.heap.borrow_mut();
        let i = index as usize;
        let o = heap.obj(object.get());
        let there = o.elements.get(i).is_some_and(|v| v.kind() != Kind::Hole);
        if !o.class.stores_its_indices() || !there && !heap.takes_new_element(o, index) {
            return Ok(false);
        }
        let o = heap.obj_mut(object.get());
        if i >= o.elements.len() {
            o.elements.resize(i + 1, Value::hole());
        }
        o.elements[i] = value.get();
        if o.class == Class::Array {
            o.length = o.length.max(index + 1);
        }
        Ok(true)
    }

    fn remove(&self, object: Value, key: Key) {
        let mut heap = self.heap.borrow_mut();
        if let Some((realm, g)) = heap.global_of(heap.obj(object), key) {
            if let Some(g) = heap.realms.get_mut(realm as usize).and_then(|r| r.as_mut()).and_then(|r| r.globals.get_mut(g)) {
                (g.present, g.value, g.setter) = (false, Value::hole(), Value::undefined());
            }
            return;
        }
        let o = heap.obj_mut(object);
        if let Key::Index(i) = key {
            if let Some(slot) = o.elements.get_mut(i as usize) {
                *slot = Value::hole();
                while o.elements.last().is_some_and(|v| v.kind() == Kind::Hole) {
                    o.elements.pop();
                }
            }
        }
        o.props.retain(|p| p.key != key);
    }

    fn own_keys(&self, object: Value, out: &mut Vec<Key>) {
        let heap = self.heap.borrow();
        let o = heap.obj(object);
        let start = out.len();
        out.extend(o.elements.iter().enumerate().filter(|(_, v)| v.kind() != Kind::Hole).map(|(i, _)| Key::Index(i as u32)));
        out.extend(o.props.iter().map(|p| p.key).filter(|k| matches!(k, Key::Index(_))));
        out[start..].sort_unstable();
        if o.class == Class::Array {
            out.push(names::LENGTH);
        }
        if o.class == Class::Global {
            let realm = o.slots.first().and_then(|v| v.as_int32()).unwrap_or(0) as u32;
            if let Some(slot) = heap.realms.get(realm as usize).and_then(|r| r.as_ref()) {
                let mut globals: Vec<&Global> = slot.globals.iter().filter(|g| g.present).collect();
                globals.sort_unstable_by_key(|g| g.stamp);
                out.extend(globals.into_iter().map(|g| Key::Name(g.atom)));
            }
        }
        out.extend(o.props.iter().map(|p| p.key).filter(|k| matches!(k, Key::Name(_))));
        out.extend(o.props.iter().map(|p| p.key).filter(|k| matches!(k, Key::Symbol(_))));
    }

    fn length(&self, array: Value) -> u32 {
        self.heap.borrow().obj(array).length
    }

    fn set_length(&self, array: Value, length: u32) {
        let mut heap = self.heap.borrow_mut();
        let o = heap.obj_mut(array);
        o.length = length;
        o.elements.truncate(length as usize);
        o.props.retain(|p| !matches!(p.key, Key::Index(i) if i >= length));
        while o.elements.last().is_some_and(|v| v.kind() == Kind::Hole) {
            o.elements.pop();
        }
    }

    fn length_writable(&self, array: Value) -> bool {
        self.heap.borrow().obj(array).length_writable
    }

    fn freeze_length(&self, array: Value) {
        self.heap.borrow_mut().obj_mut(array).length_writable = false;
    }

    /// The heap stays borrowed while the row is lent, so a closure that changes anything panics.
    fn with_elements<R>(&self, object: Value, f: impl FnOnce(&[Value]) -> R) -> Option<R> {
        if !self.lends_elements.get() {
            return None;
        }
        let heap = self.heap.borrow();
        let o = heap.obj(object);
        if !o.class.stores_its_indices() {
            return None;
        }
        self.lent.set(self.lent.get() + 1);
        let result = f(&o.elements);
        self.lent.set(self.lent.get() - 1);
        Some(result)
    }

    fn table_len(&self, table: Value) -> u32 {
        self.heap.borrow().table(table).entries.len() as u32
    }

    fn table_get(&self, table: Value, key: Value) -> Option<Value> {
        let heap = self.heap.borrow();
        let same = heap.same_key(key);
        let table = heap.table(table);
        table.numbers.get(&same).map(|number| table.entries[number].1)
    }

    fn table_put(&self, table: &Cell<Value>, key: &Cell<Value>, value: &Cell<Value>) -> Result<Put, OutOfMemory> {
        self.collect_if_stressed();
        let mut heap = self.heap.borrow_mut();
        let same = heap.same_key(key.get());
        let table = heap.table_mut(table.get());
        if let Some(number) = table.numbers.get(&same) {
            table.entries.get_mut(number).expect("a key's entry").1 = value.get();
            return Ok(Put::Done);
        }
        let room = table.room();
        let Some(places) = room.for_one_more(self.table_most) else { return Ok(Put::Full) };
        let used = if room.used < places && places == room.places { room.used } else { room.live };
        table.room = Room { places, used: used + 1, live: 0 };
        table.entries.insert(table.next, (as_key(key.get()), value.get()));
        table.numbers.insert(same, table.next);
        table.next += 1;
        Ok(Put::Done)
    }

    fn table_remove(&self, table: &Cell<Value>, key: &Cell<Value>) -> bool {
        self.collect_if_stressed();
        let mut heap = self.heap.borrow_mut();
        let same = heap.same_key(key.get());
        let table = heap.table_mut(table.get());
        let Some(number) = table.numbers.remove(&same) else { return false };
        table.entries.remove(&number);
        let room = table.room();
        let places = room.after_deletion();
        if places != room.places {
            table.room = Room { places, used: room.live, live: 0 };
        }
        true
    }

    fn table_clear(&self, table: Value) {
        let mut heap = self.heap.borrow_mut();
        let table = heap.table_mut(table);
        table.entries.clear();
        table.numbers.clear();
        table.room = Room::NONE;
    }

    fn table_next(&self, table: Value, from: Cursor) -> Option<(Value, Value, Cursor)> {
        let heap = self.heap.borrow();
        let (&number, &(key, value)) = heap.table(table).entries.range(from.number..).next()?;
        Some((key, value, Cursor { number: number + 1, place: 0 }))
    }

    fn new_bytes(&self, length: u64, maximum: Option<u64>) -> Result<Value, OutOfMemory> {
        if length > MOST_BYTES {
            return Err(OutOfMemory);
        }
        self.room_for_bytes(length, maximum.unwrap_or(0))?;
        let new = self.alloc(OBJECT, |_| Object::Bytes(Bytes { data: vec![0; length as usize], maximum, detached: false }))?;
        self.heap.borrow_mut().count_bytes((0, None), (length, maximum));
        Ok(new)
    }

    fn bytes_info(&self, bytes: Value) -> BytesInfo {
        let heap = self.heap.borrow();
        let bytes = heap.bytes(bytes);
        BytesInfo { length: bytes.data.len() as u64, maximum: bytes.maximum, detached: bytes.detached }
    }

    fn set_bytes_length(&self, bytes: &Cell<Value>, length: u64) -> Result<bool, OutOfMemory> {
        self.collect_if_stressed();
        let now = self.bytes_info(bytes.get());
        if now.detached || now.maximum.is_none_or(|maximum| length > maximum) {
            return Ok(false);
        }
        if length > MOST_BYTES {
            return Err(OutOfMemory);
        }
        self.room_for_bytes(length.saturating_sub(now.length), 0)?;
        let mut heap = self.heap.borrow_mut();
        heap.bytes_mut(bytes.get()).set_length(length);
        heap.count_bytes((now.length, None), (length, None));
        Ok(true)
    }

    fn transfer_bytes(&self, bytes: &Cell<Value>, length: u64, maximum: Option<u64>) -> Result<Option<Value>, OutOfMemory> {
        let now = self.bytes_info(bytes.get());
        if now.detached {
            return Ok(None);
        }
        if length > MOST_BYTES {
            return Err(OutOfMemory);
        }
        self.room_for_bytes(length.saturating_sub(now.length), maximum.unwrap_or(0).saturating_sub(now.maximum.unwrap_or(0)))?;
        let new = self.alloc(OBJECT, |_| Object::Bytes(Bytes::default()))?;
        let mut heap = self.heap.borrow_mut();
        let emptied = Bytes { data: Vec::new(), maximum: now.maximum.map(|_| 0), detached: true };
        let data = std::mem::replace(heap.bytes_mut(bytes.get()), emptied).data;
        let mut moved = Bytes { data, maximum, detached: false };
        moved.set_length(length);
        *heap.bytes_mut(new) = moved;
        heap.count_bytes((now.length, now.maximum), (length, maximum));
        Ok(Some(new))
    }

    fn copy_bytes(&self, from: (Value, u64), to: (Value, u64), count: u64) -> bool {
        let mut heap = self.heap.borrow_mut();
        let places = heap.bytes(from.0).span(from.1, count).zip(heap.bytes(to.0).span(to.1, count));
        let Some((source, target)) = places else { return false };
        let copy = heap.bytes(from.0).data[source].to_vec();
        heap.bytes_mut(to.0).data[target].copy_from_slice(&copy);
        true
    }

    fn read_bytes<const N: usize>(&self, bytes: Value, at: u64) -> Option<[u8; N]> {
        let heap = self.heap.borrow();
        let bytes = heap.bytes(bytes);
        bytes.data[bytes.span(at, N as u64)?].try_into().ok()
    }

    fn write_bytes<const N: usize>(&self, bytes: Value, at: u64, value: [u8; N]) -> bool {
        let mut heap = self.heap.borrow_mut();
        let bytes = heap.bytes_mut(bytes);
        let Some(span) = bytes.span(at, N as u64) else { return false };
        bytes.data[span].copy_from_slice(&value);
        true
    }

    fn global(&self, atom: u32) -> u32 {
        self.heap.borrow_mut().global_number(atom)
    }

    fn global_get(&self, global: u32) -> Value {
        self.global_get_impl(global)
    }

    fn global_put(&self, global: u32, value: Value) -> bool {
        self.global_put_impl(global, value)
    }

    fn set_pending(&self, value: Value) {
        self.pending.set(value);
    }

    fn take_pending(&self) -> Value {
        self.pending.replace(Value::undefined())
    }

    fn pin(&self, value: Value) -> u32 {
        self.pin_impl(value)
    }

    fn pinned(&self, handle: u32) -> Value {
        self.pinned_impl(handle)
    }

    fn set_pinned(&self, handle: u32, value: Value) {
        self.set_pinned_impl(handle, value);
    }

    fn unpin(&self, handle: u32) {
        self.unpin_impl(handle);
    }

    fn function_realm(&self, function: Value) -> u32 {
        self.function_realm_impl(function)
    }

    fn active_realm(&self) -> u32 {
        self.active_realm_impl()
    }

    fn new_realm(&self) -> u32 {
        self.new_realm_impl()
    }

    fn switch_realm(&self, realm: u32) {
        self.switch_realm_impl(realm);
    }

    fn drop_realm(&self, realm: u32) {
        self.drop_realm_impl(realm);
    }

    fn realm_global(&self, realm: u32) -> Value {
        self.realm_global_impl(realm)
    }

    fn alloc_host(&self, proto: &Cell<Value>, class: Class, slots: u8, payload: Box<dyn Any>) -> Result<Value, OutOfMemory> { self.alloc_host_impl(proto, class, slots, payload) }
    fn with_host_data<R>(&self, object: Value, f: impl FnOnce(&dyn Any) -> R) -> Option<R> { self.with_host_data_impl(object, f) }
    fn take_host_data(&self, object: Value) -> Option<Box<dyn Any>> { self.take_host_data_impl(object) }
    fn pending_finalizers(&self) -> usize { self.pending_finalizers_impl() }
    fn release_finalized(&self) -> usize { self.release_finalized_impl() }
    fn take_bytes(&self, bytes: Vec<u8>) -> Result<Value, OutOfMemory> { self.take_bytes_impl(bytes) }
    fn external_bytes(&self) -> usize { self.external_bytes_impl() }
    fn collect(&self) { self.collect(); }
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
    fn drain_cleared_finalizers(&self) {}
    fn pop_pending_cleanup(&self) -> Option<(Value, Value)> { self.pop_pending_cleanup_impl() }
}

#[cfg(test)]
mod tests {
    use super::Bytes;

    #[test]
    fn a_shorter_buffer_counts_what_it_holds() {
        let mut bytes = Bytes::default();
        for length in [1000, 10, 5000, 5001, 0, 3] {
            bytes.set_length(length);
            assert_eq!((bytes.data.len() as u64, bytes.data.capacity() as u64), (length, length));
        }
    }
}
