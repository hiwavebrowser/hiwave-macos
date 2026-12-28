//! Multi-realm and persistent handle helpers for [`Model`].

use super::{Code, Heap, Model, Obj, Object, Value};
use crate::registers::{intrinsic, is_agent_register};
use crate::store::{Attrs, Class, Key, Kind, Word};

/// A named property of a realm's global object.
pub(super) struct Global {
    pub(super) atom: u32,
    pub(super) present: bool,
    pub(super) attrs: Attrs,
    pub(super) value: Value,
    pub(super) setter: Value,
    /// When it was last added: the order `own_keys` gives.
    pub(super) stamp: u64,
    pub(super) lex_state: u8,
    pub(super) lex_value: Value,
}

impl Heap {
    /// The realm and global number a named key of a live realm's global object refers to.
    pub(super) fn global_of(&self, object: &Obj, key: Key) -> Option<(u32, usize)> {
        match key {
            Key::Name(atom) if object.class == Class::Global => {
                let realm = object.slots.first().and_then(|v| v.as_int32()).unwrap_or(0) as u32;
                let live = self.realms.get(realm as usize).and_then(|r| r.as_ref()).is_some();
                live.then(|| (realm, self.global_numbers.get(&atom).map_or(usize::MAX, |g| *g as usize)))
            }
            _ => None,
        }
    }

    pub(super) fn global_number(&mut self, atom: u32) -> u32 {
        if let Some(&g) = self.global_numbers.get(&atom) {
            return g;
        }
        let g = self.global_atoms.len() as u32;
        self.global_atoms.push(atom);
        self.global_numbers.insert(atom, g);
        g
    }

    pub(super) fn ensure_global(&mut self, realm: u32, g: usize) -> Option<&mut Global> {
        let atoms = &self.global_atoms;
        let slot = self.realms.get_mut(realm as usize)?.as_mut()?;
        while slot.globals.len() <= g {
            let atom = atoms[slot.globals.len()];
            slot.globals.push(Global {
                atom,
                present: false,
                attrs: Attrs::NONE,
                value: Value::hole(),
                setter: Value::undefined(),
                stamp: 0,
                lex_state: 0,
                lex_value: Value::hole(),
            });
        }
        Some(&mut slot.globals[g])
    }
}

pub(super) struct RealmData {
    pub(super) regs: [Value; intrinsic::FLOOR],
    pub(super) globals: Vec<Global>,
}

impl Default for RealmData {
    fn default() -> Self {
        RealmData { regs: [Value::undefined(); intrinsic::FLOOR], globals: Vec::new() }
    }
}

impl Model {
    pub(super) fn pin_impl(&self, value: Value) -> u32 {
        let mut heap = self.heap.borrow_mut();
        if let Some(slot) = heap.free_pins.pop() {
            let entry = &mut heap.pins[slot as usize];
            debug_assert!(entry.is_none());
            *entry = Some(value);
            return slot;
        }
        let slot = u32::try_from(heap.pins.len()).expect("fewer than 2^32 pinned handles");
        heap.pins.push(Some(value));
        slot
    }

    pub(super) fn pinned_impl(&self, handle: u32) -> Value {
        self.heap
            .borrow()
            .pins
            .get(handle as usize)
            .copied()
            .flatten()
            .expect("a live pinned handle")
    }

    pub(super) fn set_pinned_impl(&self, handle: u32, value: Value) {
        let mut heap = self.heap.borrow_mut();
        let entry = heap.pins.get_mut(handle as usize).expect("a live pinned handle");
        assert!(entry.is_some(), "a live pinned handle");
        *entry = Some(value);
    }

    pub(super) fn unpin_impl(&self, handle: u32) {
        let mut heap = self.heap.borrow_mut();
        let entry = heap.pins.get_mut(handle as usize).expect("a live pinned handle");
        assert!(entry.take().is_some(), "a live pinned handle");
        heap.free_pins.push(handle);
    }

    pub(super) fn function_realm_impl(&self, function: Value) -> u32 {
        if function.kind() != Kind::Object {
            return 0;
        }
        match self.heap.borrow().object(function) {
            Object::Obj(o) => match o.code {
                Code::Script { realm, .. } | Code::Native { realm, .. } => realm,
                Code::None => 0,
            },
            _ => 0,
        }
    }

    pub(super) fn active_realm_impl(&self) -> u32 {
        self.heap.borrow().active_realm
    }

    pub(super) fn new_realm_impl(&self) -> u32 {
        let mut heap = self.heap.borrow_mut();
        let id = u32::try_from(heap.realms.len()).expect("fewer than 2^32 realms");
        heap.realms.push(Some(RealmData::default()));
        id
    }

    pub(super) fn switch_realm_impl(&self, realm: u32) {
        let mut heap = self.heap.borrow_mut();
        let current = heap.active_realm;
        if current == realm {
            return;
        }
        if heap.realms.get(realm as usize).and_then(|r| r.as_ref()).is_none() {
            return;
        }
        if let Some(slot) = heap.realms[current as usize].as_mut() {
            for i in 0..intrinsic::FLOOR {
                if !is_agent_register(i) {
                    slot.regs[i] = self.registers[i].get();
                }
            }
        }
        let target = heap.realms[realm as usize].as_mut().expect("checked live");
        for i in 0..intrinsic::FLOOR {
            if !is_agent_register(i) {
                self.registers[i].set(target.regs[i]);
                target.regs[i] = Value::undefined();
            }
        }
        heap.active_realm = realm;
    }

    pub(super) fn drop_realm_impl(&self, realm: u32) {
        let mut heap = self.heap.borrow_mut();
        assert!(realm != 0 && realm != heap.active_realm, "cannot drop the main or active realm");
        let data = heap.realms.get_mut(realm as usize).and_then(Option::take).expect("a live realm");
        let global = data.regs[intrinsic::GLOBAL];
        if global.kind() != Kind::Object {
            return;
        }
        let mut present: Vec<Global> = data.globals.into_iter().filter(|g| g.present).collect();
        present.sort_unstable_by_key(|g| g.stamp);
        let o = heap.obj_mut(global);
        for g in present {
            o.props.push(super::Prop { key: Key::Name(g.atom), attrs: g.attrs, value: g.value, setter: g.setter });
        }
    }

    pub(super) fn realm_global_impl(&self, realm: u32) -> Value {
        let heap = self.heap.borrow();
        if realm == heap.active_realm {
            self.registers[intrinsic::GLOBAL].get()
        } else {
            heap.realms.get(realm as usize).and_then(|r| r.as_ref()).expect("a live realm").regs[intrinsic::GLOBAL]
        }
    }

    pub(super) fn global_get_impl(&self, global: u32) -> Value {
        let heap = self.heap.borrow();
        let Some(slot) = heap.realms[heap.active_realm as usize].as_ref() else { return Value::hole() };
        let Some(g) = slot.globals.get(global as usize) else { return Value::hole() };
        if g.lex_state != 0 {
            return g.lex_value;
        }
        if g.present && !g.attrs.accessor() {
            g.value
        } else {
            Value::hole()
        }
    }

    pub(super) fn global_put_impl(&self, global: u32, value: Value) -> bool {
        let mut heap = self.heap.borrow_mut();
        let active = heap.active_realm as usize;
        let Some(slot) = heap.realms[active].as_mut() else { return false };
        let Some(g) = slot.globals.get_mut(global as usize) else { return false };
        if g.lex_state != 0 {
            if g.lex_state == 1 && g.lex_value.kind() != Kind::Hole {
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

    pub(super) fn global_has_lex_impl(&self, global: u32) -> bool {
        let heap = self.heap.borrow();
        heap.realms[heap.active_realm as usize]
            .as_ref()
            .and_then(|s| s.globals.get(global as usize))
            .is_some_and(|g| g.lex_state != 0)
    }

    pub(super) fn global_lex_status_impl(&self, global: u32) -> u8 {
        let heap = self.heap.borrow();
        let Some(g) = heap.realms[heap.active_realm as usize]
            .as_ref()
            .and_then(|s| s.globals.get(global as usize))
        else {
            return 0;
        };
        if g.lex_state == 0 {
            0
        } else if g.lex_value.kind() == Kind::Hole {
            if g.lex_state == 2 { 3 } else { 1 }
        } else if g.lex_state == 2 {
            2
        } else {
            0
        }
    }

    pub(super) fn global_declare_lex_impl(&self, global: u32, immutable: bool) {
        let mut heap = self.heap.borrow_mut();
        let active = heap.active_realm;
        if let Some(g) = heap.ensure_global(active, global as usize) {
            g.lex_state = if immutable { 2 } else { 1 };
            g.lex_value = Value::hole();
        }
    }

    pub(super) fn global_init_lex_impl(&self, global: u32, value: Value) {
        let mut heap = self.heap.borrow_mut();
        let active = heap.active_realm as usize;
        if let Some(g) = heap.realms[active].as_mut().and_then(|s| s.globals.get_mut(global as usize)) {
            g.lex_value = value;
        }
    }
}
