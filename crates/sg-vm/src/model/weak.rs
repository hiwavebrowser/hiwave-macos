//! Weak collections, ephemeron tracing, host-data objects, and zero-copy external bytes for [`Model`].

use super::{index, tagged, Bytes, Code, Heap, Model, Object, SameKey, Value, OBJECT, PAYLOAD};
use crate::store::{Class, Kind, OutOfMemory, Word};
use std::any::Any;
use std::cell::Cell;
use std::collections::HashMap;

pub(super) struct WeakMapData {
    pub(super) entries: HashMap<SameKey, (Value, Value)>,
}

pub(super) struct WeakSetData {
    pub(super) entries: HashMap<SameKey, Value>,
}

pub(super) struct WeakCellData {
    pub(super) target: Value,
    pub(super) registry: Value,
    pub(super) held: Value,
    pub(super) notify: bool,
}

impl Bytes {
    /// Where `count` bytes from `at` are.
    pub(super) fn span(&self, at: u64, count: u64) -> Option<std::ops::Range<usize>> {
        let end = at.checked_add(count).filter(|&end| end <= self.data.len() as u64)?;
        Some(at as usize..end as usize)
    }

    /// Makes them this long, with no more memory than that takes.
    pub(super) fn set_length(&mut self, length: u64) {
        let length = length as usize;
        self.data.reserve_exact(length.saturating_sub(self.data.len()));
        self.data.resize(length, 0);
        self.data.shrink_to_fit();
    }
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

impl Model {
    pub(super) fn collect(&self) {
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
                g.lex_value = forward(g.lex_value, &mut new);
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
        finish_weak_collect(heap, &mut old, old_base, &mut moved, &mut new, &mut scanned);
        heap.limit = (new.len() * 2).max(1 << 16);
        let pieces = || new.iter().filter_map(|object| if let Object::Bytes(bytes) = object { Some(bytes) } else { None });
        heap.bytes = pieces().map(|bytes| bytes.data.len() as u64).sum();
        heap.maximums = pieces().filter_map(|bytes| bytes.maximum).fold(0, u64::saturating_add);
        heap.objects = new;
    }

    pub(super) fn alloc_host_impl(
        &self,
        proto: &Cell<Value>,
        class: Class,
        slots: u8,
        payload: Box<dyn Any>,
    ) -> Result<Value, OutOfMemory> {
        let mut payload = Some(payload);
        self.alloc(OBJECT, |_| {
            let mut obj = self.object(proto.get(), class, slots, Code::None);
            if let Object::Obj(o) = &mut obj {
                o.host_data = payload.take();
            }
            obj
        })
    }

    pub(super) fn with_host_data_impl<R>(&self, object: Value, f: impl FnOnce(&dyn Any) -> R) -> Option<R> {
        if object.kind() != Kind::Object {
            return None;
        }
        let heap = self.heap.borrow();
        let Object::Obj(o) = heap.object(object) else { return None };
        let payload = o.host_data.as_deref()?;
        Some(f(payload))
    }

    pub(super) fn take_host_data_impl(&self, object: Value) -> Option<Box<dyn Any>> {
        if object.kind() != Kind::Object {
            return None;
        }
        let mut heap = self.heap.borrow_mut();
        let i = index(object, heap.base, heap.objects.len());
        let Object::Obj(o) = &mut heap.objects[i] else { return None };
        o.host_data.take()
    }

    pub(super) fn pending_finalizers_impl(&self) -> usize {
        self.heap.borrow().dead_host.len()
    }

    pub(super) fn release_finalized_impl(&self) -> usize {
        let dead = std::mem::take(&mut self.heap.borrow_mut().dead_host);
        let count = dead.len();
        drop(dead);
        count
    }

    pub(super) fn take_bytes_impl(&self, data: Vec<u8>) -> Result<Value, OutOfMemory> {
        let len = data.len() as u64;
        if self.heap.borrow().bytes.saturating_add(len) > super::ALL_BYTES {
            return Err(OutOfMemory);
        }
        let mut data = Some(data);
        let value = self.alloc(OBJECT, |_| Object::Bytes(Bytes { data: data.take().unwrap_or_default(), maximum: None, detached: false }))?;
        self.heap.borrow_mut().bytes += len;
        Ok(value)
    }

    pub(super) fn external_bytes_impl(&self) -> usize {
        self.heap.borrow().bytes as usize
    }

    pub(super) fn weak_map_get_impl(&self, map: Value, key: Value) -> Option<Value> {
        let heap = self.heap.borrow();
        let same = heap.same_key(key);
        heap.obj(map).weak_map.as_ref()?.entries.get(&same).map(|&(_, v)| v)
    }

    pub(super) fn weak_map_set_impl(
        &self,
        map: &Cell<Value>,
        key: &Cell<Value>,
        value: &Cell<Value>,
    ) -> Result<(), OutOfMemory> {
        let mut heap = self.heap.borrow_mut();
        let same = heap.same_key(key.get());
        let (k, v) = (key.get(), value.get());
        heap.obj_mut(map.get())
            .weak_map
            .get_or_insert_with(|| Box::new(WeakMapData { entries: HashMap::new() }))
            .entries
            .insert(same, (k, v));
        Ok(())
    }

    pub(super) fn weak_map_delete_impl(&self, map: Value, key: Value) -> bool {
        let mut heap = self.heap.borrow_mut();
        let same = heap.same_key(key);
        heap.obj_mut(map).weak_map.as_mut().is_some_and(|w| w.entries.remove(&same).is_some())
    }

    pub(super) fn weak_set_has_impl(&self, set: Value, key: Value) -> bool {
        let heap = self.heap.borrow();
        let same = heap.same_key(key);
        heap.obj(set).weak_set.as_ref().is_some_and(|w| w.entries.contains_key(&same))
    }

    pub(super) fn weak_set_add_impl(&self, set: &Cell<Value>, key: &Cell<Value>) -> Result<(), OutOfMemory> {
        let mut heap = self.heap.borrow_mut();
        let same = heap.same_key(key.get());
        let k = key.get();
        heap.obj_mut(set.get())
            .weak_set
            .get_or_insert_with(|| Box::new(WeakSetData { entries: HashMap::new() }))
            .entries
            .insert(same, k);
        Ok(())
    }

    pub(super) fn weak_set_delete_impl(&self, set: Value, key: Value) -> bool {
        let mut heap = self.heap.borrow_mut();
        let same = heap.same_key(key);
        heap.obj_mut(set).weak_set.as_mut().is_some_and(|w| w.entries.remove(&same).is_some())
    }

    pub(super) fn new_weak_ref_impl(&self, target: &Cell<Value>) -> Result<Value, OutOfMemory> {
        let cell = self.alloc(OBJECT, |_| {
            Object::WeakCell(WeakCellData {
                target: target.get(),
                registry: Value::undefined(),
                held: Value::undefined(),
                notify: false,
            })
        })?;
        self.heap.borrow_mut().kept_objects.push(target.get());
        Ok(cell)
    }

    pub(super) fn weak_ref_deref_impl(&self, cell: Value) -> Option<Value> {
        let mut heap = self.heap.borrow_mut();
        let Object::WeakCell(c) = heap.object(cell) else { return None };
        let target = c.target;
        if target.kind() == Kind::Hole {
            None
        } else {
            heap.kept_objects.push(target);
            Some(target)
        }
    }

    pub(super) fn clear_kept_objects_impl(&self) {
        self.heap.borrow_mut().kept_objects.clear();
    }

    pub(super) fn new_finalizer_cell_impl(
        &self,
        target: &Cell<Value>,
        registry: &Cell<Value>,
        held: &Cell<Value>,
    ) -> Result<Value, OutOfMemory> {
        self.alloc(OBJECT, |_| {
            Object::WeakCell(WeakCellData {
                target: target.get(),
                registry: registry.get(),
                held: held.get(),
                notify: true,
            })
        })
    }

    pub(super) fn cancel_finalizer_cell_impl(&self, cell: Value) -> bool {
        let mut heap = self.heap.borrow_mut();
        let i = index(cell, heap.base, heap.objects.len());
        let Object::WeakCell(c) = &mut heap.objects[i] else { return false };
        if c.registry.is_undefined() {
            return false;
        }
        c.target = Value::hole();
        c.registry = Value::undefined();
        c.held = Value::undefined();
        true
    }

    pub(super) fn is_finalizer_live_impl(&self, cell: Value) -> bool {
        let heap = self.heap.borrow();
        matches!(heap.object(cell), Object::WeakCell(c) if !c.registry.is_undefined())
    }

    pub(super) fn drain_cleared_finalizers_impl(&self) {
        let mut heap = self.heap.borrow_mut();
        let cells = std::mem::take(&mut heap.cleared_finalizers);
        for cell in cells {
            let i = index(cell, heap.base, heap.objects.len());
            let pair = if let Object::WeakCell(c) = &mut heap.objects[i] {
                if !c.registry.is_undefined() {
                    let reg = c.registry;
                    let held = c.held;
                    c.registry = Value::undefined();
                    c.held = Value::undefined();
                    Some((reg, held))
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(pair) = pair {
                heap.pending_cleanups.push_back(pair);
            }
        }
    }

    pub(super) fn pop_pending_cleanup_impl(&self) -> Option<(Value, Value)> {
        self.heap.borrow_mut().pending_cleanups.pop_front()
    }
}

/// Completes ephemeron fixpoint tracing, clears dead weak entries/cells, and queues finalized host payloads.
pub(super) fn finish_weak_collect(
    heap: &mut Heap,
    old: &mut [Object],
    old_base: u64,
    moved: &mut [Option<u64>],
    new: &mut Vec<Object>,
    scanned: &mut usize,
) {
    let base = heap.base;
    let old_len = old.len();
    let is_live = |v: Value, moved: &[Option<u64>]| -> Option<Value> {
        if !matches!(v.kind(), Kind::String | Kind::Symbol | Kind::BigInt | Kind::Object) {
            return Some(v);
        }
        let i = index(v, old_base, old_len);
        moved[i].map(|to| Value(v.0 & !PAYLOAD | to))
    };

    let forward = |v: Value, old: &mut [Object], moved: &mut [Option<u64>], new: &mut Vec<Object>| {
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

    // Ephemeron fixpoint: forward values of live WeakMap entries whose keys are live, then drain new objects.
    loop {
        let mut progress = false;
        for idx in 0..new.len() {
            let has_weak_map = matches!(&new[idx], Object::Obj(o) if o.weak_map.is_some());
            if !has_weak_map {
                continue;
            }
            let mut obj = std::mem::replace(&mut new[idx], Object::Moved);
            if let Object::Obj(o) = &mut obj {
                if let Some(wm) = &mut o.weak_map {
                    for (k, v) in wm.entries.values_mut() {
                        if is_live(*k, moved).is_some() && is_live(*v, moved).is_none() {
                            // Record forwarding in `moved` without overwriting `*v` yet; the final sweep rewrites both.
                            let _ = forward(*v, old, moved, new);
                            progress = true;
                        }
                    }
                }
            }
            new[idx] = obj;
        }
        if !progress {
            break;
        }
        while *scanned < new.len() {
            let mut object = std::mem::replace(&mut new[*scanned], Object::Moved);
            match &mut object {
                Object::Env { outer, slots } => {
                    *outer = forward(*outer, old, moved, new);
                    slots.iter_mut().for_each(|v| *v = forward(*v, old, moved, new));
                }
                Object::Obj(o) => {
                    o.proto = forward(o.proto, old, moved, new);
                    o.elements.iter_mut().chain(&mut o.slots).for_each(|v| *v = forward(*v, old, moved, new));
                    for p in &mut o.props {
                        p.value = forward(p.value, old, moved, new);
                        p.setter = forward(p.setter, old, moved, new);
                    }
                    if let Some(table) = &mut o.table {
                        for (key, value) in table.entries.values_mut() {
                            (*key, *value) = (forward(*key, old, moved, new), forward(*value, old, moved, new));
                        }
                    }
                    if let Code::Script { env, this, .. } = &mut o.code {
                        *env = forward(*env, old, moved, new);
                        *this = this.map(|v| forward(v, old, moved, new));
                    }
                }
                Object::Symbol { description, .. } => *description = forward(*description, old, moved, new),
                Object::WeakCell(c) => {
                    c.registry = forward(c.registry, old, moved, new);
                    c.held = forward(c.held, old, moved, new);
                }
                Object::String(_) | Object::BigInt { .. } | Object::Bytes(_) | Object::Moved => {}
            }
            new[*scanned] = object;
            *scanned += 1;
        }
    }

    // Retain only still-live cleared finalizer cells (never resurrecting dead registries).
    heap.cleared_finalizers.retain_mut(|cell| {
        let Some(moved_cell) = is_live(*cell, moved) else { return false };
        *cell = moved_cell;
        true
    });

    // Clear dead entries from WeakMap, WeakSet, and WeakCell.
    for (idx, obj) in new.iter_mut().enumerate() {
        match obj {
            Object::Obj(o) => {
                if let Some(wm) = &mut o.weak_map {
                    wm.entries.retain(|_, (k, v)| {
                        let Some(nk) = is_live(*k, moved) else { return false };
                        let nv = is_live(*v, moved).expect("ephemeron value forwarded");
                        *k = nk;
                        *v = nv;
                        true
                    });
                }
                if let Some(ws) = &mut o.weak_set {
                    ws.entries.retain(|_, k| {
                        let Some(nk) = is_live(*k, moved) else { return false };
                        *k = nk;
                        true
                    });
                }
            }
            Object::WeakCell(c) => {
                if c.target.kind() != Kind::Hole {
                    if let Some(nt) = is_live(c.target, moved) {
                        c.target = nt;
                    } else {
                        c.target = Value::hole();
                        if c.notify && !c.registry.is_undefined() {
                            // Keep `registry`/`held` intact until `drain_cleared_finalizers` at end_of_turn so
                            // `unregister(token)` within the same turn still sees the cell as active.
                            heap.cleared_finalizers.push(tagged(OBJECT, base + idx as u64));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    // Move dead host payloads to `dead_host` without dropping inside `collect`.
    for dead in old.iter_mut() {
        if let Object::Obj(o) = dead {
            if let Some(payload) = o.host_data.take() {
                heap.dead_host.push(payload);
            }
        }
    }
}
