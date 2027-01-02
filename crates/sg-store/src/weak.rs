//! Weak collections (`WeakMap`, `WeakSet`, `WeakRef`, `FinalizationRegistry`), host-data objects, and zero-copy
//! external bytes on [`HeapStore`], backed by `sg-heap`'s ephemerons, weak cells, and queued host finalizers.

use crate::{
    attributes, handle, oom, property_key, Global, HeapStore, A, BYTES_KIND, EPHEMERON_KIND, FINALIZER_KIND, FIXED,
    INLINE, NUMBER, PROTO, WEAK_CELL_KIND, WEAK_TABLE_KIND,
};
use sg_heap::{Heap, Local, Scope};
use sg_object::{object, Root};
use sg_value::Value;
use sg_vm::{intrinsic, Attrs, Class, Key, OutOfMemory, Word};
use std::any::Any;
use std::cell::Cell;

fn mix_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

/// Whether a weak-cell or ephemeron key slot has been cleared: `sg-heap` writes `W::EMPTY`
/// (`Value::undefined()`) when GC collects the target, and explicit deletes write `Value::hole()`.
#[inline(always)]
fn is_dead_weak_key(v: Value) -> bool {
    matches!(v.kind(), sg_value::Kind::Hole | sg_value::Kind::Undefined)
}

/// Maximum dead slots a `WeakMap`/`WeakSet` write probe will tolerate before compacting & shrinking.
const WEAK_REHASH_TOMBSTONES: u32 = 8;

impl HeapStore {
    pub(crate) fn alloc_host_impl(
        &self,
        proto: &Cell<Value>,
        class: Class,
        slots: u8,
        payload: Box<dyn Any>,
    ) -> Result<Value, OutOfMemory> {
        let scope = self.heap.scope();
        let proto = handle(&scope, proto.get());
        let mut shapes = self.shapes.borrow_mut();
        let shape = shapes.root(Root { proto: None, class: class as u8, inline_slots: INLINE });
        let object = object::new_host(&scope, shape, &shapes, FIXED + u32::from(slots), payload).map_err(oom)?;
        object::set_extra(&scope, &shapes, object, PROTO, proto);
        if class == Class::Array {
            object::set_extra(&scope, &shapes, object, A, handle(&scope, Value::int32(0)));
        }
        Ok(scope.get(object))
    }

    pub(crate) fn with_host_data_impl<R>(&self, object: Value, f: impl FnOnce(&dyn Any) -> R) -> Option<R> {
        self.heap.with_host_data(object, f)
    }

    pub(crate) fn take_host_data_impl(&self, object: Value) -> Option<Box<dyn Any>> {
        self.heap.take_host_data(object)
    }

    pub(crate) fn pending_finalizers_impl(&self) -> usize {
        self.heap.pending_finalizers()
    }

    pub(crate) fn release_finalized_impl(&self) -> usize {
        self.heap.release_finalized()
    }

    pub(crate) fn take_bytes_impl(&self, bytes: Vec<u8>) -> Result<Value, OutOfMemory> {
        let scope = self.heap.scope();
        let b = scope.take_bytes(BYTES_KIND, bytes, None).map_err(|_| OutOfMemory)?;
        Ok(scope.get(b))
    }

    pub(crate) fn external_bytes_impl(&self) -> usize {
        self.heap.external_bytes()
    }

    pub(crate) fn collect_impl(&self) {
        self.collect_and_sweep_metadata();
    }

    fn weak_key_hash(&self, scope: &Scope<Value>, key: Local) -> u32 {
        match scope.get(key).kind() {
            sg_value::Kind::Object => {
                if self.identity.get() >= 0xFF_FFF0 {
                    self.identity_wrapped.set(true);
                }
                mix_u32(object::identity(scope, key, &self.identity))
            }
            sg_value::Kind::Symbol => {
                let num = scope.peek(key, NUMBER).as_int32().expect("a symbol's number") as u32;
                mix_u32(num ^ 0x5a5a_a5a5)
            }
            _ => 0,
        }
    }

    fn weak_table_of<'s>(&self, scope: &'s Scope<Value>, container: Local) -> Option<Local<'s>> {
        let table = object::extra(scope, &self.shapes.borrow(), container, A);
        table.is_heap_pointer().then(|| handle(scope, table))
    }

    fn alloc_weak_table<'s>(&self, scope: &'s Scope<Value>, cap: u32) -> Result<Local<'s>, OutOfMemory> {
        debug_assert!(cap.is_power_of_two() && cap >= 8);
        let table = scope.alloc(WEAK_TABLE_KIND, cap + 1).map_err(oom)?;
        scope.store(table, 0, handle(scope, Value::int32(0)));
        Ok(table)
    }

    /// Removes slot `hole` (`0..cap`) from open-addressed linear-probing `table` using Knuth
    /// Algorithm R (zero allocations), preserving every live entry's probe chain and decrementing
    /// `table[0]` (`used`).
    fn remove_weak_slot(&self, scope: &Scope<Value>, table: Local, mut hole: u32) {
        let cap = scope.slots(table) - 1;
        let mask = cap - 1;
        let undef = scope.immediate(Value::undefined());
        let scratch = scope.immediate(Value::undefined());
        let key_scratch = scope.immediate(Value::undefined());
        scope.store(table, 1 + hole, undef);
        let mut cur = (hole + 1) & mask;
        while cur != hole {
            scope.load_into(scratch, table, 1 + cur);
            if scope.get(scratch).is_undefined() {
                break;
            }
            scope.load_into(key_scratch, scratch, 0);
            if !is_dead_weak_key(scope.get(key_scratch)) {
                let home = self.weak_key_hash(scope, key_scratch) & mask;
                if ((hole.wrapping_sub(home)) & mask) < ((cur.wrapping_sub(home)) & mask) {
                    scope.store(table, 1 + hole, scratch);
                    scope.store(table, 1 + cur, undef);
                    hole = cur;
                }
            }
            cur = (cur + 1) & mask;
        }
        let used = scope.peek(table, 0).as_int32().unwrap_or(0);
        if used > 0 {
            scope.store(table, 0, scope.immediate(Value::int32(used - 1)));
        }
    }

    /// Clears dead slots immediately preceding an empty slot `end_pos` (zero allocations), so
    /// read-only probes over GC-cleared clusters shrink dead tails without breaking live chains.
    fn prune_weak_tail(&self, scope: &Scope<Value>, table: Local, end_pos: u32, max_steps: u32) {
        let cap = scope.slots(table) - 1;
        let mask = cap - 1;
        let undef = scope.immediate(Value::undefined());
        let scratch = scope.immediate(Value::undefined());
        let mut removed = 0i32;
        let mut pos = end_pos.wrapping_sub(1) & mask;
        for _ in 0..max_steps.min(cap) {
            scope.load_into(scratch, table, 1 + pos);
            if scope.get(scratch).is_undefined() {
                break;
            }
            if !is_dead_weak_key(scope.peek(scratch, 0)) {
                break;
            }
            scope.store(table, 1 + pos, undef);
            removed += 1;
            pos = pos.wrapping_sub(1) & mask;
        }
        if removed > 0 {
            let used = scope.peek(table, 0).as_int32().unwrap_or(0);
            scope.store(table, 0, scope.immediate(Value::int32((used - removed).max(0))));
        }
    }

    fn rehash_weak_table<'s>(
        &self,
        scope: &'s Scope<Value>,
        container: Local,
        old: Local,
    ) -> Result<Local<'s>, OutOfMemory> {
        let old_cap = scope.slots(old) - 1;
        let mut live = 0u32;
        let scratch = scope.immediate(Value::undefined());
        for i in 1..=old_cap {
            scope.load_into(scratch, old, i);
            if scope.get(scratch).is_heap_pointer() && !is_dead_weak_key(scope.peek(scratch, 0)) {
                live += 1;
            }
        }
        // Compact and shrink when dead entries were reclaimed; double only when live entries fill >= 50%.
        let new_cap = if live * 2 < old_cap {
            live.saturating_mul(4).max(8).next_power_of_two().min(old_cap.max(8))
        } else {
            old_cap.checked_mul(2).ok_or(OutOfMemory)?
        };
        let new_table = self.alloc_weak_table(scope, new_cap)?;
        let mask = new_cap - 1;
        let mut inserted = 0u32;
        for i in 1..=old_cap {
            let inner = scope.child();
            let entry = inner.load(old, i);
            if !inner.get(entry).is_heap_pointer() {
                continue;
            }
            let entry_key = inner.load(entry, 0);
            if is_dead_weak_key(inner.get(entry_key)) {
                continue;
            }
            let start = self.weak_key_hash(&inner, entry_key) & mask;
            for step in 0..new_cap {
                let slot = 1 + ((start + step) & mask);
                if inner.peek(new_table, slot).is_undefined() {
                    inner.store(new_table, slot, entry);
                    inserted += 1;
                    break;
                }
            }
        }
        scope.store(new_table, 0, handle(scope, Value::int32(inserted as i32)));
        object::set_extra(scope, &self.shapes.borrow(), container, A, new_table);
        Ok(new_table)
    }

    pub(crate) fn weak_map_get_impl(&self, map: Value, key: Value) -> Option<Value> {
        let scope = self.heap.scope();
        let map = handle(&scope, map);
        let key = handle(&scope, key);
        let table = self.weak_table_of(&scope, map)?;
        let cap = scope.slots(table) - 1;
        let mask = cap - 1;
        let key_bits = scope.get(key).bits();
        let start = self.weak_key_hash(&scope, key) & mask;
        let cell = scope.immediate(Value::undefined());
        let mut tombstones = 0u32;
        for step in 0..cap {
            let pos = (start + step) & mask;
            scope.load_into(cell, table, 1 + pos);
            if scope.get(cell).is_undefined() {
                if tombstones > 0 {
                    self.prune_weak_tail(&scope, table, pos, step);
                }
                return None;
            }
            let entry_key = scope.peek(cell, 0);
            if entry_key.bits() == key_bits {
                return Some(scope.peek(cell, 1));
            }
            if is_dead_weak_key(entry_key) {
                tombstones += 1;
            }
        }
        None
    }

    pub(crate) fn weak_map_set_impl(
        &self,
        map: &Cell<Value>,
        key: &Cell<Value>,
        value: &Cell<Value>,
    ) -> Result<(), OutOfMemory> {
        let scope = self.heap.scope();
        let map = handle(&scope, map.get());
        let key = handle(&scope, key.get());
        let value = handle(&scope, value.get());
        let mut table = match self.weak_table_of(&scope, map) {
            Some(t) => t,
            None => {
                let t = self.alloc_weak_table(&scope, 8)?;
                object::set_extra(&scope, &self.shapes.borrow(), map, A, t);
                t
            }
        };
        let cap = scope.slots(table) - 1;
        let mask = cap - 1;
        let key_bits = scope.get(key).bits();
        let start = self.weak_key_hash(&scope, key) & mask;
        let cell = scope.immediate(Value::undefined());
        let mut first_tombstone = None;
        let mut tombstones = 0u32;
        let mut empty_slot = None;
        for step in 0..cap {
            let slot = 1 + ((start + step) & mask);
            scope.load_into(cell, table, slot);
            if scope.get(cell).is_undefined() {
                empty_slot = Some(slot);
                break;
            }
            let entry_key = scope.peek(cell, 0);
            if is_dead_weak_key(entry_key) {
                first_tombstone.get_or_insert(slot);
                tombstones += 1;
            } else if entry_key.bits() == key_bits {
                scope.store(cell, 1, value);
                if tombstones >= WEAK_REHASH_TOMBSTONES {
                    let _ = self.rehash_weak_table(&scope, map, table);
                }
                return Ok(());
            }
        }
        let used = scope.peek(table, 0).as_int32().unwrap_or(0) as u32;
        if let Some(tomb) = first_tombstone.filter(|_| tombstones < WEAK_REHASH_TOMBSTONES && used * 10 <= cap * 7) {
            scope.load_into(cell, table, tomb);
            scope.store(cell, 0, key);
            scope.store(cell, 1, value);
            return Ok(());
        }
        if empty_slot.is_none() || (used + 1) * 10 > cap * 7 || tombstones >= WEAK_REHASH_TOMBSTONES {
            table = self.rehash_weak_table(&scope, map, table)?;
            let new_cap = scope.slots(table) - 1;
            let new_mask = new_cap - 1;
            let new_start = self.weak_key_hash(&scope, key) & new_mask;
            empty_slot = (0..new_cap)
                .map(|s| 1 + ((new_start + s) & new_mask))
                .find(|&slot| scope.peek(table, slot).is_undefined());
        }
        let slot = empty_slot.expect("compacted weak table has empty slot");
        let new_cell = scope.alloc_ephemeron(EPHEMERON_KIND, 1).map_err(oom)?;
        scope.store(new_cell, 0, key);
        scope.store(new_cell, 1, value);
        scope.store(table, slot, new_cell);
        let used = scope.peek(table, 0).as_int32().unwrap_or(0);
        scope.store(table, 0, handle(&scope, Value::int32(used + 1)));
        Ok(())
    }

    pub(crate) fn weak_map_delete_impl(&self, map: Value, key: Value) -> bool {
        let scope = self.heap.scope();
        let map = handle(&scope, map);
        let key = handle(&scope, key);
        let Some(table) = self.weak_table_of(&scope, map) else { return false };
        let cap = scope.slots(table) - 1;
        let mask = cap - 1;
        let key_bits = scope.get(key).bits();
        let start = self.weak_key_hash(&scope, key) & mask;
        let cell = scope.immediate(Value::undefined());
        let mut tombstones = 0u32;
        for step in 0..cap {
            let pos = (start + step) & mask;
            scope.load_into(cell, table, 1 + pos);
            if scope.get(cell).is_undefined() {
                if tombstones > 0 {
                    self.prune_weak_tail(&scope, table, pos, step);
                }
                return false;
            }
            let entry_key = scope.peek(cell, 0);
            if entry_key.bits() == key_bits {
                let hole = scope.immediate(Value::hole());
                scope.store(cell, 0, hole);
                scope.store(cell, 1, hole);
                self.remove_weak_slot(&scope, table, pos);
                return true;
            }
            if is_dead_weak_key(entry_key) {
                tombstones += 1;
            }
        }
        false
    }

    pub(crate) fn weak_set_has_impl(&self, set: Value, key: Value) -> bool {
        let scope = self.heap.scope();
        let set = handle(&scope, set);
        let key = handle(&scope, key);
        let Some(table) = self.weak_table_of(&scope, set) else { return false };
        let cap = scope.slots(table) - 1;
        let mask = cap - 1;
        let key_bits = scope.get(key).bits();
        let start = self.weak_key_hash(&scope, key) & mask;
        let cell = scope.immediate(Value::undefined());
        let mut tombstones = 0u32;
        for step in 0..cap {
            let pos = (start + step) & mask;
            scope.load_into(cell, table, 1 + pos);
            if scope.get(cell).is_undefined() {
                if tombstones > 0 {
                    self.prune_weak_tail(&scope, table, pos, step);
                }
                return false;
            }
            let entry_key = scope.peek(cell, 0);
            if entry_key.bits() == key_bits {
                return true;
            }
            if is_dead_weak_key(entry_key) {
                tombstones += 1;
            }
        }
        false
    }

    pub(crate) fn weak_set_add_impl(&self, set: &Cell<Value>, key: &Cell<Value>) -> Result<(), OutOfMemory> {
        let scope = self.heap.scope();
        let set = handle(&scope, set.get());
        let key = handle(&scope, key.get());
        let mut table = match self.weak_table_of(&scope, set) {
            Some(t) => t,
            None => {
                let t = self.alloc_weak_table(&scope, 8)?;
                object::set_extra(&scope, &self.shapes.borrow(), set, A, t);
                t
            }
        };
        let cap = scope.slots(table) - 1;
        let mask = cap - 1;
        let key_bits = scope.get(key).bits();
        let start = self.weak_key_hash(&scope, key) & mask;
        let cell = scope.immediate(Value::undefined());
        let mut first_tombstone = None;
        let mut tombstones = 0u32;
        let mut empty_slot = None;
        for step in 0..cap {
            let slot = 1 + ((start + step) & mask);
            scope.load_into(cell, table, slot);
            if scope.get(cell).is_undefined() {
                empty_slot = Some(slot);
                break;
            }
            let entry_key = scope.peek(cell, 0);
            if is_dead_weak_key(entry_key) {
                first_tombstone.get_or_insert(slot);
                tombstones += 1;
            } else if entry_key.bits() == key_bits {
                if tombstones >= WEAK_REHASH_TOMBSTONES {
                    let _ = self.rehash_weak_table(&scope, set, table);
                }
                return Ok(());
            }
        }
        let used = scope.peek(table, 0).as_int32().unwrap_or(0) as u32;
        if let Some(tomb) = first_tombstone.filter(|_| tombstones < WEAK_REHASH_TOMBSTONES && used * 10 <= cap * 7) {
            scope.load_into(cell, table, tomb);
            scope.store(cell, 0, key);
            return Ok(());
        }
        if empty_slot.is_none() || (used + 1) * 10 > cap * 7 || tombstones >= WEAK_REHASH_TOMBSTONES {
            table = self.rehash_weak_table(&scope, set, table)?;
            let new_cap = scope.slots(table) - 1;
            let new_mask = new_cap - 1;
            let new_start = self.weak_key_hash(&scope, key) & new_mask;
            empty_slot = (0..new_cap)
                .map(|s| 1 + ((new_start + s) & new_mask))
                .find(|&slot| scope.peek(table, slot).is_undefined());
        }
        let slot = empty_slot.expect("compacted weak set has empty slot");
        let new_cell = scope.alloc_weak(WEAK_CELL_KIND, 0, false).map_err(oom)?;
        scope.store(new_cell, 0, key);
        scope.store(table, slot, new_cell);
        let used = scope.peek(table, 0).as_int32().unwrap_or(0);
        scope.store(table, 0, handle(&scope, Value::int32(used + 1)));
        Ok(())
    }

    pub(crate) fn weak_set_delete_impl(&self, set: Value, key: Value) -> bool {
        let scope = self.heap.scope();
        let set = handle(&scope, set);
        let key = handle(&scope, key);
        let Some(table) = self.weak_table_of(&scope, set) else { return false };
        let cap = scope.slots(table) - 1;
        let mask = cap - 1;
        let key_bits = scope.get(key).bits();
        let start = self.weak_key_hash(&scope, key) & mask;
        let cell = scope.immediate(Value::undefined());
        let mut tombstones = 0u32;
        for step in 0..cap {
            let pos = (start + step) & mask;
            scope.load_into(cell, table, 1 + pos);
            if scope.get(cell).is_undefined() {
                if tombstones > 0 {
                    self.prune_weak_tail(&scope, table, pos, step);
                }
                return false;
            }
            let entry_key = scope.peek(cell, 0);
            if entry_key.bits() == key_bits {
                scope.store(cell, 0, scope.immediate(Value::hole()));
                self.remove_weak_slot(&scope, table, pos);
                return true;
            }
            if is_dead_weak_key(entry_key) {
                tombstones += 1;
            }
        }
        false
    }

    pub(crate) fn new_weak_ref_impl(&self, target: &Cell<Value>) -> Result<Value, OutOfMemory> {
        let scope = self.heap.scope();
        let target = handle(&scope, target.get());
        let cell = scope.alloc_weak(WEAK_CELL_KIND, 0, false).map_err(oom)?;
        scope.store(cell, 0, target);
        self.roots.kept_objects.borrow_mut().push(scope.get(target));
        Ok(scope.get(cell))
    }

    pub(crate) fn weak_ref_deref_impl(&self, cell: Value) -> Option<Value> {
        let target = self.heap.read_slot(cell, 0)?;
        if is_dead_weak_key(target) {
            None
        } else {
            self.roots.kept_objects.borrow_mut().push(target);
            Some(target)
        }
    }

    pub(crate) fn clear_kept_objects_impl(&self) {
        self.roots.kept_objects.borrow_mut().clear();
    }

    pub(crate) fn new_finalizer_cell_impl(
        &self,
        target: &Cell<Value>,
        registry: &Cell<Value>,
        held: &Cell<Value>,
    ) -> Result<Value, OutOfMemory> {
        let scope = self.heap.scope();
        let target = handle(&scope, target.get());
        let registry = handle(&scope, registry.get());
        let held = handle(&scope, held.get());
        let cell = scope.alloc_weak(FINALIZER_KIND, 2, true).map_err(oom)?;
        scope.store(cell, 0, target);
        scope.store(cell, 1, registry);
        scope.store(cell, 2, held);
        Ok(scope.get(cell))
    }

    pub(crate) fn cancel_finalizer_cell_impl(&self, cell: Value) -> bool {
        let scope = self.heap.scope();
        let cell = handle(&scope, cell);
        if scope.peek(cell, 1).is_undefined() {
            return false;
        }
        scope.store(cell, 0, handle(&scope, Value::hole()));
        scope.store(cell, 1, handle(&scope, Value::undefined()));
        scope.store(cell, 2, handle(&scope, Value::undefined()));
        true
    }

    pub(crate) fn is_finalizer_live_impl(&self, cell: Value) -> bool {
        self.heap.read_slot(cell, 1).is_some_and(|v| !v.is_undefined())
    }

    pub(crate) fn drain_cleared_finalizers_impl(&self) {
        let scope = self.heap.scope();
        let drained = scope.drain_cleared_weak();
        let mut pending = self.roots.pending_cleanups.borrow_mut();
        for cell in drained {
            let reg = scope.peek(cell, 1);
            if !reg.is_undefined() {
                let held = scope.peek(cell, 2);
                scope.store(cell, 1, handle(&scope, Value::undefined()));
                scope.store(cell, 2, handle(&scope, Value::undefined()));
                pending.push_back((reg, held));
            }
        }
    }

    pub(crate) fn pop_pending_cleanup_impl(&self) -> Option<(Value, Value)> {
        self.roots.pending_cleanups.borrow_mut().pop_front()
    }

    pub(crate) fn global_has_lex_impl(&self, global: u32) -> bool {
        self.roots.globals.borrow().get(global as usize).is_some_and(|g| g.lex_state != 0)
    }

    pub(crate) fn global_lex_status_impl(&self, global: u32) -> u8 {
        let globals = self.roots.globals.borrow();
        let Some(g) = globals.get(global as usize) else { return 0 };
        if g.lex_state == 0 {
            0
        } else if g.lex_value.kind() == sg_value::Kind::Hole {
            if g.lex_state == 2 { 3 } else { 1 }
        } else if g.lex_state == 2 {
            2
        } else {
            0
        }
    }

    pub(crate) fn global_declare_lex_impl(&self, global: u32, immutable: bool) {
        let idx = global as usize;
        let atoms = self.roots.global_atoms.borrow();
        let mut globals = self.roots.globals.borrow_mut();
        while globals.len() <= idx {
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
        globals[idx].lex_state = if immutable { 2 } else { 1 };
        globals[idx].lex_value = Value::hole();
    }

    pub(crate) fn global_init_lex_impl(&self, global: u32, value: Value) {
        let wrote = {
            let mut globals = self.roots.globals.borrow_mut();
            if let Some(g) = globals.get_mut(global as usize) {
                g.lex_value = value;
                true
            } else {
                false
            }
        };
        if wrote && self.heap.is_young(value) {
            self.roots.young_globals.borrow_mut().push(global);
        }
    }

    pub(crate) fn pin_impl(&self, value: Value) -> u32 {
        let slot = {
            let mut pins = self.roots.pins.borrow_mut();
            if let Some(slot) = self.roots.free_pins.borrow_mut().pop() {
                let entry = &mut pins[slot as usize];
                debug_assert!(entry.is_none());
                *entry = Some(value);
                slot
            } else {
                let slot = u32::try_from(pins.len()).expect("fewer than 2^32 pinned handles");
                pins.push(Some(value));
                slot
            }
        };
        self.note_young_pin(slot, value);
        slot
    }

    pub(crate) fn pinned_impl(&self, handle: u32) -> Value {
        self.roots
            .pins
            .borrow()
            .get(handle as usize)
            .copied()
            .flatten()
            .expect("a live pinned handle")
    }

    pub(crate) fn set_pinned_impl(&self, handle: u32, value: Value) {
        {
            let mut pins = self.roots.pins.borrow_mut();
            let entry = pins.get_mut(handle as usize).expect("a live pinned handle");
            assert!(entry.is_some(), "a live pinned handle");
            *entry = Some(value);
        }
        self.note_young_pin(handle, value);
    }

    pub(crate) fn unpin_impl(&self, handle: u32) {
        let mut pins = self.roots.pins.borrow_mut();
        let entry = pins.get_mut(handle as usize).expect("a live pinned handle");
        assert!(entry.take().is_some(), "a live pinned handle");
        self.roots.free_pins.borrow_mut().push(handle);
    }

    pub(crate) fn is_live_realm(&self, realm: u32) -> bool {
        realm == self.roots.active_realm.get()
            || self.roots.realms.borrow().get(realm as usize).and_then(|r| r.as_ref()).is_some()
    }

    pub(crate) fn drop_realm_impl(&self, realm: u32) {
        assert!(realm != 0 && realm != self.roots.active_realm.get(), "cannot drop the main or active realm");
        let data = self
            .roots
            .realms
            .borrow_mut()
            .get_mut(realm as usize)
            .and_then(Option::take)
            .expect("a live realm");
        let global = data.regs[intrinsic::GLOBAL];
        if global.kind() != sg_value::Kind::Object {
            return;
        }
        let mut present: Vec<Global> = data.globals.into_iter().filter(|g| g.present).collect();
        if present.is_empty() {
            return;
        }
        present.sort_unstable_by_key(|g| g.stamp);
        let scope = self.heap.scope();
        let target = handle(&scope, global);
        let entries: Vec<(u32, Attrs, Local<'_>, Local<'_>)> = present
            .into_iter()
            .map(|g| (g.atom, g.attrs, handle(&scope, g.value), handle(&scope, g.setter)))
            .collect();
        let mut shapes = self.shapes.borrow_mut();
        object::to_dictionary(&scope, &mut shapes, target);
        self.bump_shape_epoch_if_proto(global);
        for (atom, attrs, value, setter) in entries {
            let key = property_key(Key::Name(atom));
            let prop_attrs = attributes(attrs);
            let res = if attrs.accessor() {
                object::define_accessor(&scope, &mut shapes, target, key, prop_attrs, value, setter)
            } else {
                object::define_data(&scope, &mut shapes, target, key, prop_attrs, value)
            };
            if res.is_err() {
                break;
            }
        }
    }

    /// Returns a weak handle to this store's heap for thread-level collection.
    pub fn collect_handle(&self) -> CollectHandle {
        CollectHandle(std::rc::Rc::downgrade(&self.heap))
    }
}

/// Weak handle to a [`HeapStore`]'s heap for thread-level collection without extending its lifetime.
#[derive(Clone)]
pub struct CollectHandle(std::rc::Weak<Heap<Value>>);

impl CollectHandle {
    /// Whether the underlying store is still alive.
    pub fn is_alive(&self) -> bool {
        self.0.strong_count() > 0
    }

    /// Runs a full collection and releases finalized host payloads if the store is still alive.
    /// Returns live heap bytes after collection, or `None` once the store has been dropped.
    pub fn collect(&self) -> Option<u64> {
        let heap = self.0.upgrade()?;
        heap.collect();
        heap.release_finalized();
        Some(heap.used_bytes() as u64)
    }
}
