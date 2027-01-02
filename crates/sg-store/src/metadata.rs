//! Safe-point metadata sweeping for [`HeapStore`]: reclaims dead [`ShapeId`]s, unreferenced dynamic atoms,
//! and collected dynamic symbols so unique-property, symbol, and navigation churn hits a flat memory plateau.

use crate::{
    attributes, handle, oom, pack_tag, property_key, HeapStore, A, B, C, DESCRIPTION, ENV_KIND, EXTRA, FIXED, INLINE,
    NUMBER, PROTO, SCRIPT, SCRIPT_WITH_THIS, SYMBOL_KIND, TAG, WEAK_CELL_KIND, WELL_KNOWN_SYMBOLS,
};
use sg_object::{object, Root, ShapeId};
use sg_value::Value;
use sg_vm::{names, Attrs, Class, Key, OutOfMemory, Store, Word};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

/// Cached root and freshly-furnished shape words on [`HeapStore`] (`0` = uncached, cleared on shape sweep).
#[derive(Default)]
pub(crate) struct CachedShapes {
    pub(crate) ordinary_root: Cell<u64>,
    pub(crate) array_root: Cell<u64>,
    pub(crate) function_root: Cell<u64>,
    pub(crate) fn_arrow: Cell<u64>,
    pub(crate) fn_ctor: Cell<u64>,
    pub(crate) fn_proto: Cell<u64>,
    pub(crate) arguments_mapped: Cell<u64>,
    pub(crate) arguments_unmapped: Cell<u64>,
    /// The shape of an `Object.prototype` that has none of the fields of a property descriptor.
    pub(crate) no_descriptor_fields: Cell<Option<ShapeId>>,
}

impl CachedShapes {
    pub(crate) fn clear(&self) {
        self.ordinary_root.set(0);
        self.array_root.set(0);
        self.function_root.set(0);
        self.fn_arrow.set(0);
        self.fn_ctor.set(0);
        self.fn_proto.set(0);
        self.arguments_mapped.set(0);
        self.arguments_unmapped.set(0);
        self.no_descriptor_fields.set(None);
    }
}

/// Fast non-cryptographic multiply-xor hasher for internal atom and global lookup tables.
#[derive(Default, Clone, Copy)]
pub(crate) struct FxBuildHasher;

pub(crate) struct FxHasher(u64);

impl std::hash::BuildHasher for FxBuildHasher {
    type Hasher = FxHasher;
    #[inline]
    fn build_hasher(&self) -> FxHasher {
        FxHasher(0)
    }
}

impl std::hash::Hasher for FxHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
    #[inline]
    fn write(&mut self, mut bytes: &[u8]) {
        const K: u64 = 0x517c_c1b7_2722_0a95;
        let mut h = self.0;
        while bytes.len() >= 8 {
            let w = u64::from_ne_bytes(bytes[..8].try_into().expect("8 bytes"));
            h = (h.rotate_left(5) ^ w).wrapping_mul(K);
            bytes = &bytes[8..];
        }
        if bytes.len() >= 4 {
            let w = u64::from(u32::from_ne_bytes(bytes[..4].try_into().expect("4 bytes")));
            h = (h.rotate_left(5) ^ w).wrapping_mul(K);
            bytes = &bytes[4..];
        }
        for &b in bytes {
            h = (h.rotate_left(5) ^ u64::from(b)).wrapping_mul(K);
        }
        self.0 = h;
    }
    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.0 = (self.0.rotate_left(5) ^ u64::from(i)).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.write_u64(i as u64);
    }
}

pub(crate) type FxHashMap<K, V> = HashMap<K, V, FxBuildHasher>;

/// Minimum metadata growth before `end_of_turn` triggers an automatic major GC + metadata sweep.
const AUTO_SWEEP_MIN: usize = 2048;

/// Tracking state for safe-point metadata sweeping (pinned atoms, free lists, shape-symbol roots, watermarks).
#[derive(Default)]
pub(crate) struct MetadataState {
    pub(crate) pinned_atoms: RefCell<HashSet<u32>>,
    pub(crate) free_atoms: RefCell<Vec<u32>>,
    pub(crate) free_symbols: RefCell<Vec<u32>>,
    pub(crate) rooted_shape_symbols: RefCell<HashSet<u32>>,
    pub(crate) turn_symbol_ids: RefCell<HashSet<u32>>,
    pub(crate) last_swept_major: Cell<u64>,
    pub(crate) last_swept_shapes: Cell<usize>,
    pub(crate) last_swept_atoms: Cell<usize>,
    pub(crate) last_swept_symbols: Cell<usize>,
    /// Bumped whenever `ShapeTable::sweep` frees any dead `ShapeId`s.
    pub(crate) shape_epoch: Cell<u64>,
    /// How many sweeps have freed a `ShapeId`, up to `i32::MAX`. An id seen before one may name another shape after it.
    pub(crate) shape_sweeps: Cell<i32>,
    /// 30-bit epoch bumped whenever `sweep_metadata_pass` frees any dead atoms, invalidating
    /// cached atom IDs stamped into `STRING_KIND` shape words.
    pub(crate) atom_epoch: Cell<u64>,
    /// Cached `shape_epoch + 1` for which `clean_array_proto_ident` has a verified element-free prototype chain.
    pub(crate) clean_array_proto_epoch: Cell<u64>,
    /// 24-bit prototype identity (`shape_word >> 40`) of the verified clean `Array.prototype`.
    pub(crate) clean_array_proto_ident: Cell<u32>,
    /// Cached extensible non-dictionary `Class::Array` `ShapeId` bits for `clean_array_proto_epoch`.
    pub(crate) clean_array_shape: Cell<u32>,
}

impl HeapStore {
    pub(crate) fn keep_bigint_impl(&self, negative: bool, limbs: &[u64]) -> Result<u32, OutOfMemory> {
        let bigint = self.new_bigint(negative, limbs)?;
        let mut atoms = self.roots.atoms.borrow_mut();
        let atom = if let Some(slot) = self.meta.free_atoms.borrow_mut().pop() {
            debug_assert!(atoms[slot as usize].is_undefined());
            atoms[slot as usize] = bigint;
            slot
        } else {
            let slot = u32::try_from(atoms.len()).map_err(|_| OutOfMemory)?;
            atoms.push(bigint);
            slot
        };
        self.meta.pinned_atoms.borrow_mut().insert(atom);
        drop(atoms);
        self.note_young_atom(atom, bigint);
        Ok(atom)
    }

    pub(crate) fn new_symbol_impl(&self, description: &Cell<Value>, private: bool) -> Result<Value, OutOfMemory> {
        const PRIVATE_BIT: u32 = 1 << 31;
        let recycled = self.meta.free_symbols.borrow().last().copied();
        let slot = match recycled {
            Some(n) => n,
            None => {
                let len = self.roots.symbols.borrow().len();
                if len >= PRIVATE_BIT as usize {
                    return Err(OutOfMemory);
                }
                len as u32
            }
        };
        let number = if private { PRIVATE_BIT | slot } else { slot };
        let scope = self.heap.scope();
        let description = handle(&scope, description.get());
        let symbol = scope.alloc(SYMBOL_KIND, 2).map_err(oom)?;
        scope.store(symbol, DESCRIPTION, description);
        scope.store(symbol, NUMBER, handle(&scope, Value::int32(number as i32)));
        let entry = if (slot as usize) < WELL_KNOWN_SYMBOLS || private {
            scope.get(symbol)
        } else {
            let cell = scope.alloc_weak(WEAK_CELL_KIND, 0, false).map_err(oom)?;
            scope.store(cell, 0, symbol);
            scope.get(cell)
        };
        let mut symbols = self.roots.symbols.borrow_mut();
        if recycled.is_some() {
            let popped = self.meta.free_symbols.borrow_mut().pop().expect("recycled slot still present");
            debug_assert_eq!(popped, slot);
            debug_assert!(symbols[slot as usize].is_undefined());
            symbols[slot as usize] = entry;
        } else {
            debug_assert_eq!(symbols.len(), slot as usize);
            symbols.push(entry);
        }
        drop(symbols);
        self.note_young_symbol(slot, entry);
        Ok(scope.get(symbol))
    }

    pub(crate) fn symbol_key_impl(&self, symbol: Value) -> Key {
        const PRIVATE_BIT: u32 = 1 << 31;
        assert_eq!(self.heap.kind_of(symbol), Some(SYMBOL_KIND), "not a symbol");
        let number = self.heap.read_slot(symbol, NUMBER).and_then(|n| n.as_int32()).expect("a symbol's number") as u32;
        self.record_turn_symbol(number & !PRIVATE_BIT, symbol);
        if number & PRIVATE_BIT != 0 { Key::Private(number) } else { Key::Symbol(number) }
    }

    pub(crate) fn intern_impl(&self, units: &[u16]) -> Result<u32, OutOfMemory> {
        if let Some(&atom) = self.atom_numbers.borrow().get(units) {
            return Ok(atom);
        }
        let string = self.new_string(units)?;
        let mut atoms = self.roots.atoms.borrow_mut();
        let atom = if let Some(slot) = self.meta.free_atoms.borrow_mut().pop() {
            debug_assert!(atoms[slot as usize].is_undefined());
            atoms[slot as usize] = string;
            slot
        } else {
            let slot = u32::try_from(atoms.len()).map_err(|_| OutOfMemory)?;
            atoms.push(string);
            slot
        };
        self.atom_numbers.borrow_mut().insert(units.into(), atom);
        drop(atoms);
        if sg_vm::index_of(units).is_none() {
            let tag = (self.meta.atom_epoch.get() << 34) | (1u64 << 32) | u64::from(atom);
            self.heap.set_shape_of(string, tag);
        }
        self.note_young_atom(atom, string);
        Ok(atom)
    }

    #[inline]
    pub(crate) fn string_key_impl(&self, string: &Cell<Value>) -> Result<Key, OutOfMemory> {
        let s = string.get();
        let word = self.heap.shape_of(s).unwrap_or(0);
        let tag = (word >> 32) & 3;
        if tag == 2 {
            return Ok(Key::Index(word as u32));
        }
        if tag == 1 && (word >> 34) == self.meta.atom_epoch.get() {
            return Ok(Key::Name(word as u32));
        }
        self.string_key_slow(string)
    }

    #[inline(never)]
    fn string_key_slow(&self, string: &Cell<Value>) -> Result<Key, OutOfMemory> {
        let s = string.get();
        enum Found {
            Index(u32),
            Atom(u32),
            Miss(Vec<u16>),
        }
        let found = self.with_string(s, |units| {
            if let Some(i) = sg_vm::index_of(units) {
                Found::Index(i)
            } else if let Some(&atom) = self.atom_numbers.borrow().get(units) {
                Found::Atom(atom)
            } else {
                Found::Miss(units.to_vec())
            }
        });
        match found {
            Found::Index(i) => {
                self.heap.set_shape_of(s, (2u64 << 32) | u64::from(i));
                Ok(Key::Index(i))
            }
            Found::Atom(atom) => {
                let tag = (self.meta.atom_epoch.get() << 34) | (1u64 << 32) | u64::from(atom);
                self.heap.set_shape_of(s, tag);
                Ok(Key::Name(atom))
            }
            Found::Miss(units) => {
                let atom = self.intern(&units)?;
                let tag = (self.meta.atom_epoch.get() << 34) | (1u64 << 32) | u64::from(atom);
                self.heap.set_shape_of(string.get(), tag);
                Ok(Key::Name(atom))
            }
        }
    }

    pub(crate) fn concat_strings_impl(&self, a: &Cell<Value>, b: &Cell<Value>) -> Result<Value, OutOfMemory> {
        let len_a = self.heap.read_data(a.get(), 0).expect("string a length") as u32;
        let len_b = self.heap.read_data(b.get(), 0).expect("string b length") as u32;
        if let Some(dst) = self.heap.concat_nursery_units_fast(crate::STRING_KIND, a.get(), len_a, b.get(), len_b) {
            return Ok(dst);
        }
        let total = len_a.checked_add(len_b).ok_or(OutOfMemory)?;
        let scope = self.heap.scope();
        let dst = scope.alloc_data(crate::STRING_KIND, 1 + total.div_ceil(4)).map_err(crate::oom)?;
        scope.set_data(dst, 0, total.into());
        let dst_val = scope.get(dst);
        assert!(self.heap.copy_units(dst_val, 1, 0, a.get(), 1, len_a), "copy string a");
        assert!(self.heap.copy_units(dst_val, 1, len_a as usize, b.get(), 1, len_b), "copy string b");
        Ok(dst_val)
    }

    pub(crate) fn new_env_impl(&self, outer: &Cell<Value>, slots: u16) -> Result<Value, OutOfMemory> {
        let outer_val = outer.get();
        let resolved_outer = if outer_val.kind() == sg_value::Kind::Null {
            Some(outer_val)
        } else if self.heap.kind_of(outer_val) == Some(ENV_KIND) {
            Some(outer_val)
        } else if self.heap.kind_of(outer_val) == Some(object::OBJECT_KIND) {
            self.heap.read_slot(outer_val, EXTRA + B)
        } else {
            None
        };
        if let Some(env_outer) = resolved_outer {
            if let Some(env) = self.heap.alloc_nursery_env_fast(ENV_KIND, 1 + u32::from(slots), env_outer, Value::hole()) {
                return Ok(env);
            }
        }
        let scope = self.heap.scope();
        let outer = self.env_of(&scope, handle(&scope, outer.get()));
        self.allocate_env(&scope, outer, slots.into())
    }

    pub(crate) fn new_function_impl(
        &self,
        code: u32,
        env: &Cell<Value>,
        this: Option<&Cell<Value>>,
        proto: &Cell<Value>,
    ) -> Result<Value, OutOfMemory> {
        let env_val = env.get();
        let resolved_env = if env_val.kind() == sg_value::Kind::Null || self.heap.kind_of(env_val) == Some(ENV_KIND) {
            Some(env_val)
        } else if self.heap.kind_of(env_val) == Some(object::OBJECT_KIND) {
            self.heap.read_slot(env_val, EXTRA + B)
        } else {
            None
        };
        if let Some(fn_env) = resolved_env {
            let mut word = self.cached_shapes.function_root.get();
            if word == 0 {
                let shape = self.shapes.borrow_mut().root(Root { proto: None, class: Class::Function as u8, inline_slots: INLINE });
                word = u64::from(shape.to_bits()) | (u64::from(Class::Function as u8) << object::CLASS_AT);
                self.cached_shapes.function_root.set(word);
            }
            let tag = pack_tag(if this.is_some() { SCRIPT_WITH_THIS } else { SCRIPT }, self.roots.active_realm.get());
            let mut inits = [
                (EXTRA + TAG, Value::int32(tag)),
                (EXTRA + A, Value::int32(code as i32)),
                (EXTRA + B, fn_env),
                (EXTRA + C, Value::undefined()),
            ];
            let slice = if let Some(t) = this {
                inits[3].1 = t.get();
                &inits[..4]
            } else {
                &inits[..3]
            };
            if let Some(obj) = self.heap.alloc_nursery_object_fast(
                object::OBJECT_KIND,
                EXTRA + FIXED,
                word,
                EXTRA + PROTO,
                proto.get(),
                slice,
            ) {
                return Ok(obj);
            }
        }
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

    /// The shape word of a new object, `Class::Ordinary` or `Class::Array`.
    #[inline]
    pub(crate) fn root_word(&self, class: Class) -> u64 {
        let cache = if class == Class::Ordinary { &self.cached_shapes.ordinary_root } else { &self.cached_shapes.array_root };
        if cache.get() == 0 {
            let shape = self.shapes.borrow_mut().root(Root { proto: None, class: class as u8, inline_slots: INLINE });
            cache.set(u64::from(shape.to_bits()) | (u64::from(class as u8) << object::CLASS_AT));
        }
        cache.get()
    }

    pub(crate) fn new_object_impl(&self, proto: &Cell<Value>, class: Class, slots: u8) -> Result<Value, OutOfMemory> {
        if slots == 0 && matches!(class, Class::Ordinary | Class::Array) {
            let word = self.root_word(class);
            let arr_init = [(EXTRA + A, Value::int32(0))];
            let extra: &[(u32, Value)] = if class == Class::Array { &arr_init } else { &[] };
            if let Some(obj) = self.heap.alloc_nursery_object_fast(
                object::OBJECT_KIND,
                EXTRA + FIXED,
                word,
                EXTRA + PROTO,
                proto.get(),
                extra,
            ) {
                return Ok(obj);
            }
        }
        let scope = self.heap.scope();
        let proto = handle(&scope, proto.get());
        let object = self.object(&scope, proto, class, slots)?;
        Ok(scope.get(object))
    }

    /// Fast-path furnishing of a freshly allocated `Class::Function` (`length`, `name`, optional `.prototype`)
    /// using pre-cached shape transitions from `ShapeTable::add` — avoids 2–4 `define_data` / `heap.scope()` calls.
    pub(crate) fn furnish_function_impl(
        &self,
        function: &Cell<Value>,
        length: u16,
        name: u32,
        obj_proto: Option<&Cell<Value>>,
    ) -> Result<bool, OutOfMemory> {
        let fn_root_word = self.cached_shapes.function_root.get();
        if fn_root_word == 0 || self.heap.shape_of(function.get()) != Some(fn_root_word) {
            return Ok(false);
        }
        if let Some(obj_proto) = obj_proto {
            let mut ctor_word = self.cached_shapes.fn_ctor.get();
            let mut proto_word = self.cached_shapes.fn_proto.get();
            if ctor_word == 0 || proto_word == 0 {
                let mut shapes = self.shapes.borrow_mut();
                let fn_root = ShapeId::from_bits(fn_root_word as u32).expect("function root shape");
                let Some(s1) = shapes.add(fn_root, property_key(names::LENGTH), attributes(Attrs::CONFIGURABLE)) else { return Ok(false) };
                let Some(s2) = shapes.add(s1.to, property_key(names::NAME), attributes(Attrs::CONFIGURABLE)) else { return Ok(false) };
                let Some(s3) = shapes.add(s2.to, property_key(names::PROTOTYPE), attributes(Attrs::WRITABLE)) else { return Ok(false) };
                debug_assert_eq!((s1.slot.as_inline(), s2.slot.as_inline(), s3.slot.as_inline()), (Some(0), Some(1), Some(2)));
                let ord_root = shapes.root(Root { proto: None, class: Class::Ordinary as u8, inline_slots: INLINE });
                let Some(p1) = shapes.add(ord_root, property_key(names::CONSTRUCTOR), attributes(Attrs::HIDDEN)) else { return Ok(false) };
                debug_assert_eq!(p1.slot.as_inline(), Some(0));
                ctor_word = u64::from(s3.to.to_bits()) | (u64::from(Class::Function as u8) << object::CLASS_AT);
                proto_word = u64::from(p1.to.to_bits()) | (u64::from(Class::Ordinary as u8) << object::CLASS_AT);
                self.cached_shapes.fn_arrow.set(u64::from(s2.to.to_bits()) | (u64::from(Class::Function as u8) << object::CLASS_AT));
                self.cached_shapes.fn_ctor.set(ctor_word);
                self.cached_shapes.fn_proto.set(proto_word);
            }
            let f = function.get();
            let Some(proto) = self.heap.alloc_nursery_object_fast(
                object::OBJECT_KIND,
                EXTRA + FIXED,
                proto_word,
                EXTRA + PROTO,
                obj_proto.get(),
                &[(0, f)],
            ) else {
                return Ok(false);
            };
            self.heap.write_slot(f, 0, Value::int32(i32::from(length)));
            self.heap.write_slot(f, 1, self.atom_impl(name));
            self.heap.write_slot(f, 2, proto);
            self.heap.set_shape_of(f, ctor_word);
            Ok(true)
        } else {
            let mut arrow_word = self.cached_shapes.fn_arrow.get();
            if arrow_word == 0 {
                let mut shapes = self.shapes.borrow_mut();
                let fn_root = ShapeId::from_bits(fn_root_word as u32).expect("function root shape");
                let Some(s1) = shapes.add(fn_root, property_key(names::LENGTH), attributes(Attrs::CONFIGURABLE)) else { return Ok(false) };
                let Some(s2) = shapes.add(s1.to, property_key(names::NAME), attributes(Attrs::CONFIGURABLE)) else { return Ok(false) };
                debug_assert_eq!((s1.slot.as_inline(), s2.slot.as_inline()), (Some(0), Some(1)));
                arrow_word = u64::from(s2.to.to_bits()) | (u64::from(Class::Function as u8) << object::CLASS_AT);
                self.cached_shapes.fn_arrow.set(arrow_word);
            }
            let f = function.get();
            self.heap.write_slot(f, 0, Value::int32(i32::from(length)));
            self.heap.write_slot(f, 1, self.atom_impl(name));
            self.heap.set_shape_of(f, arrow_word);
            Ok(true)
        }
    }

    /// Fast-path allocation of a `Class::Arguments` object with pre-cached shape (`length`, `callee`,
    /// `[Symbol.iterator]`) and dense elements array copied directly from `args`.
    pub(crate) fn new_arguments_impl(
        &self,
        proto: &Cell<Value>,
        callee_or_thrower: &Cell<Value>,
        array_values: &Cell<Value>,
        mapped: bool,
        args: &[Cell<Value>],
    ) -> Result<Option<Value>, OutOfMemory> {
        let Ok(argc_i32) = i32::try_from(args.len()) else {
            return Ok(None);
        };
        let cache = if mapped { &self.cached_shapes.arguments_mapped } else { &self.cached_shapes.arguments_unmapped };
        let mut word = cache.get();
        if word == 0 {
            let mut shapes = self.shapes.borrow_mut();
            let root = shapes.root(Root { proto: None, class: Class::Arguments as u8, inline_slots: INLINE });
            let Some(s1) = shapes.add(root, property_key(names::LENGTH), attributes(Attrs::HIDDEN)) else {
                return Ok(None);
            };
            let callee_attrs = if mapped {
                attributes(Attrs::HIDDEN)
            } else {
                sg_object::Attributes::ACCESSOR
            };
            let Some(s2) = shapes.add(s1.to, property_key(names::CALLEE), callee_attrs) else {
                return Ok(None);
            };
            let Some(s3) = shapes.add(s2.to, property_key(Key::ITERATOR), attributes(Attrs::HIDDEN)) else {
                return Ok(None);
            };
            debug_assert_eq!((s1.slot.as_inline(), s2.slot.as_inline(), s3.slot.as_inline()), (Some(0), Some(1), Some(2)));
            word = u64::from(s3.to.to_bits()) | (u64::from(Class::Arguments as u8) << object::CLASS_AT);
            cache.set(word);
        }
        let len_val = Value::int32(argc_i32);
        let elems_val = if args.is_empty() {
            Value::undefined()
        } else {
            let Some(elems) = self.heap.alloc_nursery_dense_elements_fast(object::SLOTS_KIND, args, len_val) else {
                return Ok(None);
            };
            elems
        };
        let callee_val = if mapped {
            callee_or_thrower.get()
        } else {
            let t = callee_or_thrower.get();
            let Some(pair) = self.heap.alloc_nursery_env_fast(object::PAIR_KIND, 2, t, t) else {
                return Ok(None);
            };
            pair
        };
        let inits = [
            (0, len_val),
            (1, callee_val),
            (2, array_values.get()),
            (u32::from(INLINE) + 1, elems_val),
        ];
        Ok(self.heap.alloc_nursery_object_fast(
            object::OBJECT_KIND,
            EXTRA + FIXED + 2,
            word,
            EXTRA + PROTO,
            proto.get(),
            &inits,
        ))
    }

    pub(crate) fn atom_impl(&self, atom: u32) -> Value {
        let value = self.roots.atoms.borrow()[atom as usize];
        debug_assert!(!value.is_undefined(), "reading swept atom {atom}");
        value
    }

    /// Currently live shapes in the shape table.
    pub fn live_shapes(&self) -> usize {
        self.shapes.borrow().len()
    }

    /// Currently live interned atoms (engine names, pinned constants, globals, and live dynamic keys).
    pub fn live_atoms(&self) -> usize {
        self.roots.atoms.borrow().len() - self.meta.free_atoms.borrow().len()
    }

    /// Currently live symbols tracked by the store (well-known + live dynamic symbols).
    pub fn live_symbols(&self) -> usize {
        self.roots.symbols.borrow().len() - self.meta.free_symbols.borrow().len()
    }

    /// Bytes currently in use across the nursery and old space.
    pub fn used_bytes(&self) -> usize {
        self.heap.used_bytes()
    }

    pub(crate) fn pin_atom_impl(&self, atom: u32) {
        self.meta.pinned_atoms.borrow_mut().insert(atom);
    }

    pub(crate) fn symbol_value(&self, number: u32) -> Value {
        let entry = self.roots.symbols.borrow()[number as usize];
        debug_assert!(!entry.is_undefined(), "reading swept symbol {number}");
        if (number as usize) < WELL_KNOWN_SYMBOLS {
            entry
        } else {
            self.heap
                .read_slot(entry, 0)
                .filter(|v| v.kind() == sg_value::Kind::Symbol)
                .expect("live symbol for key")
        }
    }

    pub(crate) fn root_shape_symbol(&self, number: u32) {
        if (number as usize) < WELL_KNOWN_SYMBOLS {
            return;
        }
        if self.meta.rooted_shape_symbols.borrow_mut().insert(number) {
            let sym = self.symbol_value(number);
            self.roots.shape_symbols.borrow_mut().push(sym);
        }
    }

    pub(crate) fn record_turn_symbol(&self, number: u32, symbol: Value) {
        if (number as usize) >= WELL_KNOWN_SYMBOLS && self.meta.turn_symbol_ids.borrow_mut().insert(number) {
            self.roots.turn_symbols.borrow_mut().push(symbol);
        }
    }

    fn clear_turn_symbols(&self) {
        self.roots.turn_symbols.borrow_mut().clear();
        self.meta.turn_symbol_ids.borrow_mut().clear();
    }

    fn record_sweep_watermarks(&self) {
        self.meta.last_swept_major.set(self.heap.counters().collections_old);
        self.meta.last_swept_shapes.set(self.live_shapes());
        self.meta.last_swept_atoms.set(self.live_atoms());
        self.meta.last_swept_symbols.set(self.live_symbols());
    }

    /// Full GC + safe-point metadata sweep, reclaiming dead shapes, dead dynamic atoms, dead shape-symbols,
    /// and dead symbol weak cells in one call.
    pub(crate) fn collect_and_sweep_metadata(&self) {
        self.clear_turn_symbols();
        self.heap.collect();
        if self.sweep_metadata_pass() {
            self.heap.collect();
            if self.reclaim_dead_symbol_cells() > 0 {
                self.heap.collect();
            }
        }
        self.record_sweep_watermarks();
    }

    /// Safe-point metadata check called at the end of each turn.
    pub(crate) fn sweep_metadata_at_turn_end(&self) {
        self.clear_turn_symbols();
        let need_collect = self.live_shapes() >= self.meta.last_swept_shapes.get().saturating_mul(2).max(AUTO_SWEEP_MIN)
            || self.live_atoms() >= self.meta.last_swept_atoms.get().saturating_mul(2).max(AUTO_SWEEP_MIN)
            || self.live_symbols() >= self.meta.last_swept_symbols.get().saturating_mul(2).max(AUTO_SWEEP_MIN);
        if need_collect {
            self.collect_and_sweep_metadata();
        } else if self.heap.counters().collections_old != self.meta.last_swept_major.get() {
            let _ = self.sweep_metadata_pass();
            self.record_sweep_watermarks();
        }
    }

    fn sweep_metadata_pass(&self) -> bool {
        let mut live_shapes: HashSet<ShapeId> = HashSet::new();
        self.heap.for_each_live_shape(object::OBJECT_KIND, |word| {
            if let Some(id) = ShapeId::from_bits(word as u32) {
                live_shapes.insert(id);
            }
        });
        let shapes_before = self.shapes.borrow().len();
        self.shapes.borrow_mut().sweep(|id| live_shapes.contains(&id));
        if self.shapes.borrow().len() != shapes_before {
            self.cached_shapes.clear();
            self.meta.shape_epoch.set(self.meta.shape_epoch.get().wrapping_add(1));
            self.meta.shape_sweeps.set(self.meta.shape_sweeps.get().saturating_add(1));
        }

        let atom_len = self.roots.atoms.borrow().len();
        let mut live_atoms = vec![false; atom_len];
        for slot in live_atoms.iter_mut().take(names::TEXTS.len()) {
            *slot = true;
        }
        for &atom in self.meta.pinned_atoms.borrow().iter() {
            if let Some(slot) = live_atoms.get_mut(atom as usize) {
                *slot = true;
            }
        }
        for &atom in self.roots.global_atoms.borrow().iter() {
            if let Some(slot) = live_atoms.get_mut(atom as usize) {
                *slot = true;
            }
        }
        let mut live_shape_symbols: HashSet<u32> = HashSet::new();
        self.shapes.borrow().visit_live_keys(|key| {
            if key.as_index().is_some() || key.is_private() {
                return;
            }
            if key.is_symbol() {
                let n = key.number();
                if (n as usize) >= WELL_KNOWN_SYMBOLS {
                    live_shape_symbols.insert(n);
                }
            } else if let Some(slot) = live_atoms.get_mut(key.number() as usize) {
                *slot = true;
            }
        });

        let mut freed_atoms = 0usize;
        {
            let mut atoms = self.roots.atoms.borrow_mut();
            let mut free = self.meta.free_atoms.borrow_mut();
            for (idx, value) in atoms.iter_mut().enumerate() {
                if !value.is_undefined() && !live_atoms[idx] {
                    *value = Value::undefined();
                    free.push(idx as u32);
                    freed_atoms += 1;
                }
            }
        }
        if freed_atoms > 0 {
            self.atom_numbers.borrow_mut().retain(|_, &mut atom| live_atoms[atom as usize]);
            self.meta.atom_epoch.set(self.meta.atom_epoch.get().wrapping_add(1) & ((1u64 << 30) - 1));
        }

        let mut freed_shape_symbols = false;
        {
            let mut rooted = self.meta.rooted_shape_symbols.borrow_mut();
            let before = rooted.len();
            rooted.retain(|n| live_shape_symbols.contains(n));
            if rooted.len() < before {
                freed_shape_symbols = true;
                let mut vec = self.roots.shape_symbols.borrow_mut();
                vec.clear();
                for &n in rooted.iter() {
                    vec.push(self.symbol_value(n));
                }
            }
        }

        let freed_cells = self.reclaim_dead_symbol_cells();
        freed_atoms > 0 || freed_shape_symbols || freed_cells > 0
    }

    fn reclaim_dead_symbol_cells(&self) -> usize {
        let mut symbols = self.roots.symbols.borrow_mut();
        let mut free = self.meta.free_symbols.borrow_mut();
        let mut freed = 0usize;
        for (idx, slot) in symbols.iter_mut().enumerate().skip(WELL_KNOWN_SYMBOLS) {
            if slot.is_undefined() {
                continue;
            }
            let cleared = self.heap.read_slot(*slot, 0).is_none_or(|v| v.kind() != sg_value::Kind::Symbol);
            if cleared {
                *slot = Value::undefined();
                free.push(idx as u32);
                freed += 1;
            }
        }
        freed
    }

    #[inline]
    pub(crate) fn note_young_atom(&self, slot: u32, v: Value) {
        if self.heap.is_young(v) {
            self.roots.young_atoms.borrow_mut().push(slot);
        }
    }

    #[inline]
    pub(crate) fn note_young_symbol(&self, slot: u32, v: Value) {
        if self.heap.is_young(v) {
            self.roots.young_symbols.borrow_mut().push(slot);
        }
    }

    #[inline]
    pub(crate) fn note_young_pin(&self, slot: u32, v: Value) {
        if self.heap.is_young(v) {
            self.roots.young_pins.borrow_mut().push(slot);
        }
    }

    #[inline]
    pub(crate) fn note_young_global(&self, realm: u32, slot: u32, v: Value) {
        if !self.heap.is_young(v) {
            return;
        }
        if realm == self.roots.active_realm.get() {
            self.roots.young_globals.borrow_mut().push(slot);
        } else if let Some(r) = self.roots.realms.borrow_mut().get_mut(realm as usize).and_then(|r| r.as_mut()) {
            r.young_globals.push(slot);
        }
    }

    pub(crate) fn switch_realm_impl(&self, realm: u32) {
        let current = self.roots.active_realm.get();
        if current == realm {
            return;
        }
        let mut realms = self.roots.realms.borrow_mut();
        if realms.get(realm as usize).and_then(|r| r.as_ref()).is_none() {
            return;
        }
        let mut active_globals = self.roots.globals.borrow_mut();
        let mut active_young_globals = self.roots.young_globals.borrow_mut();
        let regs = &self.roots.registers;
        if let Some(slot) = realms[current as usize].as_mut() {
            let mut any_young = false;
            for i in 0..sg_vm::intrinsic::FLOOR {
                if !crate::is_agent_register(i) {
                    let v = regs[i].get();
                    slot.regs[i] = v;
                    any_young |= self.heap.is_young(v);
                }
            }
            slot.young_regs = any_young;
            std::mem::swap(&mut *active_globals, &mut slot.globals);
            std::mem::swap(&mut *active_young_globals, &mut slot.young_globals);
        }
        let target = realms[realm as usize].as_mut().expect("checked live");
        for i in 0..sg_vm::intrinsic::FLOOR {
            if !crate::is_agent_register(i) {
                regs[i].set(target.regs[i]);
                target.regs[i] = Value::undefined();
            }
        }
        target.young_regs = false;
        std::mem::swap(&mut *active_globals, &mut target.globals);
        std::mem::swap(&mut *active_young_globals, &mut target.young_globals);
        self.roots.active_realm.set(realm);
    }
}

impl crate::Roots {
    pub(crate) fn visit_all(&self, visit: &mut dyn FnMut(Value) -> Value) {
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

    pub(crate) fn visit_young_impl(&self, in_to: &dyn Fn(Value) -> bool, visit: &mut dyn FnMut(Value) -> Value) {
        for cell in self.registers[..self.top.get()].iter().chain([&self.pending]) {
            cell.set(visit(cell.get()));
        }
        {
            let mut atoms = self.atoms.borrow_mut();
            self.young_atoms.borrow_mut().retain(|&slot| {
                let Some(entry) = atoms.get_mut(slot as usize) else { return false };
                let v = visit(*entry);
                *entry = v;
                in_to(v)
            });
        }
        {
            let mut symbols = self.symbols.borrow_mut();
            self.young_symbols.borrow_mut().retain(|&slot| {
                let Some(entry) = symbols.get_mut(slot as usize) else { return false };
                let v = visit(*entry);
                *entry = v;
                in_to(v)
            });
        }
        for sym in self.shape_symbols.borrow_mut().iter_mut().chain(self.turn_symbols.borrow_mut().iter_mut()) {
            *sym = visit(*sym);
        }
        {
            let mut globals = self.globals.borrow_mut();
            self.young_globals.borrow_mut().retain(|&slot| {
                let Some(global) = globals.get_mut(slot as usize) else { return false };
                global.value = visit(global.value);
                global.setter = visit(global.setter);
                global.lex_value = visit(global.lex_value);
                in_to(global.value) || in_to(global.setter) || in_to(global.lex_value)
            });
        }
        let active = self.active_realm.get() as usize;
        for (idx, realm) in self.realms.borrow_mut().iter_mut().enumerate() {
            let Some(realm) = realm else { continue };
            if idx != active {
                if realm.young_regs {
                    let mut any = false;
                    for reg in &mut realm.regs {
                        *reg = visit(*reg);
                        any |= in_to(*reg);
                    }
                    realm.young_regs = any;
                }
                let globals = &mut realm.globals;
                realm.young_globals.retain(|&slot| {
                    let Some(global) = globals.get_mut(slot as usize) else { return false };
                    global.value = visit(global.value);
                    global.setter = visit(global.setter);
                    global.lex_value = visit(global.lex_value);
                    in_to(global.value) || in_to(global.setter) || in_to(global.lex_value)
                });
            }
        }
        {
            let mut pins = self.pins.borrow_mut();
            self.young_pins.borrow_mut().retain(|&slot| {
                let Some(Some(value)) = pins.get_mut(slot as usize) else { return false };
                let v = visit(*value);
                *value = v;
                in_to(v)
            });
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
