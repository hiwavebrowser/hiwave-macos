//! Safe-point metadata sweeping for [`HeapStore`]: reclaims dead [`ShapeId`]s, unreferenced dynamic atoms,
//! and collected dynamic symbols so unique-property, symbol, and navigation churn hits a flat memory plateau.

use crate::{HeapStore, WELL_KNOWN_SYMBOLS};
use sg_object::{object, ShapeId};
use sg_value::Value;
use sg_vm::names;
use std::collections::HashSet;

/// Minimum metadata growth before `end_of_turn` triggers an automatic major GC + metadata sweep.
const AUTO_SWEEP_MIN: usize = 2048;

impl HeapStore {
    /// Currently live shapes in the shape table.
    pub fn live_shapes(&self) -> usize {
        self.shapes.borrow().len()
    }

    /// Currently live interned atoms (engine names, pinned constants, globals, and live dynamic keys).
    pub fn live_atoms(&self) -> usize {
        self.roots.atoms.borrow().len() - self.free_atoms.borrow().len()
    }

    /// Currently live symbols tracked by the store (well-known + live dynamic symbols).
    pub fn live_symbols(&self) -> usize {
        self.roots.symbols.borrow().len() - self.free_symbols.borrow().len()
    }

    /// Bytes currently in use across the nursery and old space.
    pub fn used_bytes(&self) -> usize {
        self.heap.used_bytes()
    }

    pub(crate) fn pin_atom_impl(&self, atom: u32) {
        self.pinned_atoms.borrow_mut().insert(atom);
    }

    pub(crate) fn symbol_value(&self, number: u32) -> Value {
        let entry = self.roots.symbols.borrow()[number as usize];
        debug_assert!(!entry.is_undefined(), "reading swept symbol {number}");
        if (number as usize) < WELL_KNOWN_SYMBOLS {
            entry
        } else {
            self.heap
                .read_slot(entry, 0)
                .filter(|v| v.kind() != sg_value::Kind::Hole)
                .expect("live symbol for key")
        }
    }

    pub(crate) fn root_shape_symbol(&self, number: u32) {
        if (number as usize) < WELL_KNOWN_SYMBOLS {
            return;
        }
        if self.rooted_shape_symbols.borrow_mut().insert(number) {
            let sym = self.symbol_value(number);
            self.roots.shape_symbols.borrow_mut().push(sym);
        }
    }

    pub(crate) fn record_turn_symbol(&self, number: u32, symbol: Value) {
        if (number as usize) >= WELL_KNOWN_SYMBOLS && self.turn_symbol_ids.borrow_mut().insert(number) {
            self.roots.turn_symbols.borrow_mut().push(symbol);
        }
    }

    fn clear_turn_symbols(&self) {
        self.roots.turn_symbols.borrow_mut().clear();
        self.turn_symbol_ids.borrow_mut().clear();
    }

    fn record_sweep_watermarks(&self) {
        self.last_swept_major.set(self.heap.counters().collections_old);
        self.last_swept_shapes.set(self.live_shapes());
        self.last_swept_atoms.set(self.live_atoms());
        self.last_swept_symbols.set(self.live_symbols());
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
        let need_collect = self.live_shapes() >= self.last_swept_shapes.get().saturating_mul(2).max(AUTO_SWEEP_MIN)
            || self.live_atoms() >= self.last_swept_atoms.get().saturating_mul(2).max(AUTO_SWEEP_MIN)
            || self.live_symbols() >= self.last_swept_symbols.get().saturating_mul(2).max(AUTO_SWEEP_MIN);
        if need_collect {
            self.collect_and_sweep_metadata();
        } else if self.heap.counters().collections_old != self.last_swept_major.get() {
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
        for &atom in self.pinned_atoms.borrow().iter() {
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
            let mut free = self.free_atoms.borrow_mut();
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
            let mut rooted = self.rooted_shape_symbols.borrow_mut();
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
        let mut free = self.free_symbols.borrow_mut();
        let mut freed = 0usize;
        for (idx, slot) in symbols.iter_mut().enumerate().skip(WELL_KNOWN_SYMBOLS) {
            if slot.is_undefined() {
                continue;
            }
            let cleared = self.heap.read_slot(*slot, 0).is_none_or(|v| v.kind() == sg_value::Kind::Hole);
            if cleared {
                *slot = Value::undefined();
                free.push(idx as u32);
                freed += 1;
            }
        }
        freed
    }
}
