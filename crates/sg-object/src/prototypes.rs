//! The table of prototype objects: who is whose prototype, and the cells that say a chain has not changed.

use crate::{ProtoId, ShapeId, ValidityCell};
use sg_heap::Global;
use sg_value::Value;

pub(crate) struct Record {
    /// Weak: the objects made from the prototype keep it alive, through their shapes.
    pub(crate) object: Global<Value>,
    /// The prototype's own shape, a dictionary, which it keeps for life.
    pub(crate) shape: ShapeId,
    parent: Option<ProtoId>,
    /// The prototypes whose prototype this is.
    children: Vec<ProtoId>,
}

#[derive(Default)]
pub(crate) struct Prototypes {
    records: Vec<Option<Record>>,
    /// One number per record slot, raised when the slot's cell dies. It is never lowered, also not when the slot
    /// gets another prototype, so a cell that died stays dead.
    epochs: Vec<u32>,
    /// Whether the slot's current cell was given to anyone.
    issued: Vec<bool>,
    free: Vec<ProtoId>,
    live: usize,
    pub(crate) invalidations: u64,
}

impl Prototypes {
    pub(crate) fn len(&self) -> usize {
        self.live
    }

    pub(crate) fn get(&self, id: ProtoId) -> &Record {
        self.records[id.0 as usize].as_ref().expect("a prototype that was collected")
    }

    pub(crate) fn parent(&self, id: ProtoId) -> Option<ProtoId> {
        self.get(id).parent
    }

    pub(crate) fn insert(&mut self, object: Global<Value>, shape: ShapeId, parent: Option<ProtoId>) -> ProtoId {
        let record = Record { object, shape, parent, children: Vec::new() };
        let id = match self.free.pop() {
            Some(id) => id,
            None => {
                self.records.push(None);
                self.epochs.push(0);
                self.issued.push(false);
                ProtoId(u32::try_from(self.records.len() - 1).expect("fewer than 2^32 prototypes"))
            }
        };
        self.records[id.0 as usize] = Some(record);
        self.live += 1;
        if let Some(parent) = parent {
            self.record_mut(parent).children.push(id);
        }
        id
    }

    fn record_mut(&mut self, id: ProtoId) -> &mut Record {
        self.records[id.0 as usize].as_mut().expect("a prototype that was collected")
    }

    /// Whether `ancestor` is `id` or above it.
    pub(crate) fn is_on_chain(&self, id: ProtoId, ancestor: ProtoId) -> bool {
        let mut at = Some(id);
        while let Some(id) = at {
            if id == ancestor {
                return true;
            }
            at = self.parent(id);
        }
        false
    }

    /// Moves `id` under another parent, and kills the cells that covered the old chain.
    pub(crate) fn set_parent(&mut self, id: ProtoId, parent: Option<ProtoId>) {
        if let Some(old) = self.get(id).parent {
            self.record_mut(old).children.retain(|&child| child != id);
        }
        self.record_mut(id).parent = parent;
        if let Some(parent) = parent {
            self.record_mut(parent).children.push(id);
        }
        self.invalidate(id);
    }

    /// The cell for `id` and everything above it, or `None` if this slot has used up its numbers.
    pub(crate) fn cell(&mut self, id: ProtoId) -> Option<ValidityCell> {
        let epoch = self.epochs[id.0 as usize];
        if epoch == u32::MAX {
            return None;
        }
        self.issued[id.0 as usize] = true;
        Some(ValidityCell { record: id, epoch })
    }

    pub(crate) fn is_valid(&self, cell: ValidityCell) -> bool {
        self.epochs[cell.record.0 as usize] == cell.epoch
    }

    /// `id` changed in a way a lookup can see: its cell dies, and the cell of every prototype below it.
    pub(crate) fn invalidate(&mut self, id: ProtoId) {
        let mut pending = vec![id];
        while let Some(id) = pending.pop() {
            self.kill(id);
            pending.extend(&self.get(id).children);
        }
    }

    fn kill(&mut self, id: ProtoId) {
        let at = id.0 as usize;
        if std::mem::take(&mut self.issued[at]) {
            self.epochs[at] = self.epochs[at].saturating_add(1);
            self.invalidations += 1;
        }
    }

    /// Frees the records `is_dead` names. The objects are gone, so nothing can be below them but other dead ones.
    pub(crate) fn sweep(&mut self, is_dead: impl Fn(&Record) -> bool) {
        let dead: Vec<bool> = self.records.iter().map(|record| record.as_ref().is_some_and(&is_dead)).collect();
        for at in 0..dead.len() {
            if dead[at] {
                // The slot's cell dies with the prototype, whoever has it. That is not a change to a chain, so it
                // is not counted.
                self.epochs[at] = self.epochs[at].saturating_add(1);
                self.issued[at] = false;
                self.records[at] = None;
                self.live -= 1;
                // A slot that has used up its numbers can give no more cells, so no prototype is put there again.
                if self.epochs[at] != u32::MAX {
                    self.free.push(ProtoId(at as u32));
                }
            } else if let Some(record) = &mut self.records[at] {
                record.children.retain(|child| !dead[child.0 as usize]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sg_heap::{Config, Heap};

    /// Run by `cargo test -p sg-object`. Nobody can kill a cell four billion times in a test, so the count is set
    /// by hand: at the end of its numbers a slot gives out no cell, and is not given to another prototype.
    #[test]
    fn a_slot_that_has_used_up_its_numbers_is_retired() {
        let heap: Heap<Value> = Heap::new(Config::default());
        let scope = heap.scope();
        let shape = ShapeId::from_bits(1).unwrap();
        let mut table = Prototypes::default();
        let new = |table: &mut Prototypes| table.insert(scope.weak_global(scope.alloc(0, 1).unwrap()), shape, None);
        let (worn, other) = (new(&mut table), new(&mut table));
        table.epochs[worn.0 as usize] = u32::MAX - 1;
        let last = table.cell(worn).unwrap();
        table.invalidate(worn);
        assert!(!table.is_valid(last) && table.cell(worn).is_none());
        table.invalidate(worn);
        assert!(!table.is_valid(last) && table.cell(worn).is_none(), "the count does not wrap");
        table.sweep(|_| true);
        assert_eq!(table.len(), 0);
        // The other slot is used again; the worn one never.
        assert_eq!([new(&mut table), new(&mut table)], [other, ProtoId(2)]);
        assert!(!table.is_valid(last) && table.len() == 2);
    }
}
