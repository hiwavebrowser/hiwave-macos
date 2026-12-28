//! Safe-point metadata sweeping for [`HeapStore`]: reclaims dead [`ShapeId`]s, unreferenced dynamic atoms,
//! and collected dynamic symbols so unique-property, symbol, and navigation churn hits a flat memory plateau.

use crate::{handle, oom, HeapStore, DESCRIPTION, NUMBER, SYMBOL_KIND, WEAK_CELL_KIND, WELL_KNOWN_SYMBOLS};
use sg_object::{object, ShapeId};
use sg_value::Value;
use sg_vm::{names, Key, OutOfMemory, Store, Word};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;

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
        Ok(atom)
    }

    pub(crate) fn concat_strings_impl(&self, a: &Cell<Value>, b: &Cell<Value>) -> Result<Value, OutOfMemory> {
        let len_a = self.heap.read_data(a.get(), 0).expect("string a length") as u32;
        let len_b = self.heap.read_data(b.get(), 0).expect("string b length") as u32;
        let total = len_a.checked_add(len_b).ok_or(OutOfMemory)?;
        let scope = self.heap.scope();
        let dst = scope.alloc_data(crate::STRING_KIND, 1 + total.div_ceil(4)).map_err(crate::oom)?;
        scope.set_data(dst, 0, total.into());
        let dst_val = scope.get(dst);
        assert!(self.heap.copy_units(dst_val, 1, 0, a.get(), 1, len_a), "copy string a");
        assert!(self.heap.copy_units(dst_val, 1, len_a as usize, b.get(), 1, len_b), "copy string b");
        Ok(dst_val)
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
        self.shapes.borrow_mut().sweep(|id| live_shapes.contains(&id));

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
}
