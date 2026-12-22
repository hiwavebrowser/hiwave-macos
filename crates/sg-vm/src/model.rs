//! A [`Store`] in safe code, with a collector that moves every object.
//!
//! An object's address is a number that is never used twice: each collection renumbers the live objects above every
//! address given out before. Using a value the collector did not rewrite is therefore caught, not wrong.
use crate::store::{Callable, ErrorKind, Kind, OutOfMemory, Store, Word};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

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

#[derive(Clone)]
enum Object {
    String(Rc<[u16]>),
    Function { code: u32, env: Value, this: Option<Value> },
    Native(u32),
    Error(ErrorKind, #[allow(dead_code)] Rc<str>),
    Env { outer: Value, slots: Box<[Value]> },
}

#[derive(Default)]
struct Heap {
    objects: Vec<Object>,
    /// The address of `objects[0]`.
    base: u64,
    pinned: Vec<Value>,
    globals: Vec<Value>,
    names: HashMap<Vec<u16>, u32>,
    allocations: u64,
    collections: u64,
    /// Collect when there are this many objects.
    limit: usize,
}

pub struct Model {
    registers: Box<[Cell<Value>]>,
    top: Cell<usize>,
    pending: Cell<Value>,
    heap: RefCell<Heap>,
    stress: u32,
}

impl Model {
    /// `stress`: collect before every Nth allocation; 0 is only when the heap has grown.
    pub fn new(registers: usize, stress: u32) -> Self {
        Model {
            registers: (0..registers).map(|_| Cell::new(Value::undefined())).collect(),
            top: Cell::new(0),
            pending: Cell::new(Value::undefined()),
            heap: RefCell::new(Heap { limit: 1 << 16, ..Heap::default() }),
            stress,
        }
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

    fn collect(&self) {
        let mut heap = self.heap.borrow_mut();
        let heap = &mut *heap;
        let old = std::mem::take(&mut heap.objects);
        let old_base = heap.base;
        heap.base += old.len() as u64;
        heap.collections += 1;
        let mut moved: Vec<Option<u64>> = vec![None; old.len()];
        let mut new: Vec<Object> = Vec::new();
        let base = heap.base;
        let mut forward = |v: Value, new: &mut Vec<Object>| {
            if !matches!(v.kind(), Kind::String | Kind::Object) {
                return v;
            }
            let i = index(v, old_base, old.len());
            let to = *moved[i].get_or_insert_with(|| {
                new.push(old[i].clone());
                base + new.len() as u64 - 1
            });
            Value(v.0 & !PAYLOAD | to)
        };
        for cell in self.registers[..self.top.get()].iter().chain([&self.pending]) {
            cell.set(forward(cell.get(), &mut new));
        }
        for v in heap.pinned.iter_mut().chain(&mut heap.globals) {
            *v = forward(*v, &mut new);
        }
        let mut scanned = 0;
        while scanned < new.len() {
            let mut object = new[scanned].clone();
            match &mut object {
                Object::Function { env, this, .. } => {
                    *env = forward(*env, &mut new);
                    *this = this.map(|v| forward(v, &mut new));
                }
                Object::Env { outer, slots } => {
                    *outer = forward(*outer, &mut new);
                    slots.iter_mut().for_each(|v| *v = forward(*v, &mut new));
                }
                Object::String(_) | Object::Native(_) | Object::Error(..) => {}
            }
            new[scanned] = object;
            scanned += 1;
        }
        heap.limit = (new.len() * 2).max(1 << 16);
        heap.objects = new;
    }

    /// Makes room, collecting if it is time to. `make` runs after that, so it reads its cells' new values.
    fn alloc(&self, tag: u64, make: impl FnOnce(&Heap) -> Object) -> Result<Value, OutOfMemory> {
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

    /// The environment `v` holds or stands for.
    fn env(&self, v: Value) -> Value {
        match v.kind() {
            Kind::Object => match self.object(v) {
                Object::Function { env, .. } => *env,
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
}

const STRING: u64 = 0xFFFA;
const OBJECT: u64 = 0xFFFD;

impl Store for Model {
    type V = Value;

    fn registers(&self) -> &[Cell<Value>] {
        &self.registers
    }

    fn set_top(&self, top: usize) {
        debug_assert!(top <= self.registers.len());
        self.top.set(top);
    }

    fn new_string(&self, units: &[u16]) -> Result<Value, OutOfMemory> {
        self.alloc(STRING, |_| Object::String(units.into()))
    }

    fn new_function(&self, code: u32, env: &Cell<Value>, this: Option<&Cell<Value>>) -> Result<Value, OutOfMemory> {
        self.alloc(OBJECT, |h| Object::Function { code, env: h.env(env.get()), this: this.map(Cell::get) })
    }

    fn new_native(&self, native: u32) -> Result<Value, OutOfMemory> {
        self.alloc(OBJECT, |_| Object::Native(native))
    }

    fn new_error(&self, kind: ErrorKind, message: &str) -> Result<Value, OutOfMemory> {
        self.alloc(OBJECT, |_| Object::Error(kind, message.into()))
    }

    fn new_env(&self, outer: &Cell<Value>, slots: u16) -> Result<Value, OutOfMemory> {
        self.alloc(OBJECT, |h| Object::Env { outer: h.env(outer.get()), slots: vec![Value::hole(); slots.into()].into() })
    }

    fn copy_env(&self, env: &Cell<Value>) -> Result<Value, OutOfMemory> {
        self.alloc(OBJECT, |h| h.object(env.get()).clone())
    }

    fn with_string<R>(&self, string: Value, f: impl FnOnce(&[u16]) -> R) -> R {
        let units = match self.heap.borrow().object(string) {
            Object::String(units) => units.clone(),
            _ => panic!("not a string"),
        };
        f(&units)
    }

    fn callable(&self, object: Value) -> Option<Callable<Value>> {
        if object.kind() != Kind::Object {
            return None;
        }
        match self.heap.borrow().object(object) {
            Object::Function { code, this, .. } => Some(Callable::Script { code: *code, this: *this }),
            Object::Native(n) => Some(Callable::Native(*n)),
            _ => None,
        }
    }

    fn error_name(&self, object: Value) -> Option<String> {
        if object.kind() != Kind::Object {
            return None;
        }
        match self.heap.borrow().object(object) {
            Object::Error(kind, _) => Some(kind.name().to_owned()),
            _ => None,
        }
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

    fn pin_string(&self, units: &[u16]) -> Result<u32, OutOfMemory> {
        let v = self.new_string(units)?;
        let mut heap = self.heap.borrow_mut();
        heap.pinned.push(v);
        Ok(heap.pinned.len() as u32 - 1)
    }

    fn pinned(&self, string: u32) -> Value {
        self.heap.borrow().pinned[string as usize]
    }

    fn global(&self, name: &[u16]) -> u32 {
        let mut heap = self.heap.borrow_mut();
        let heap = &mut *heap;
        if let Some(&g) = heap.names.get(name) {
            return g;
        }
        let g = heap.globals.len() as u32;
        heap.globals.push(Value::hole());
        heap.names.insert(name.to_vec(), g);
        g
    }

    fn global_get(&self, global: u32) -> Value {
        self.heap.borrow().globals[global as usize]
    }

    fn global_set(&self, global: u32, value: Value) {
        self.heap.borrow_mut().globals[global as usize] = value;
    }

    fn set_pending(&self, value: Value) {
        self.pending.set(value);
    }

    fn take_pending(&self) -> Value {
        self.pending.replace(Value::undefined())
    }
}
