//! The writes that wait for the disk. A key waits once, with its last value, so what waits is no more than what the
//! areas hold, however fast a page writes.
//!
//! The file ends as if every write had been made in its turn: a key set again keeps its place among the area's
//! items, one removed and set again goes to the end, and a clear takes what waits for its area with it.

use crate::local::StorageError;
use crate::Partition;
use std::collections::{BTreeMap, HashMap};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard};

pub(crate) enum Op {
    Load(Partition, mpsc::Sender<Result<Vec<(String, String)>, StorageError>>),
    Set(Partition, Set),
    Remove(Partition, Arc<str>),
    Clear(Partition),
    ClearAll(mpsc::Sender<Result<(), StorageError>>),
    /// Answered with whether every write so far went well.
    Flush(mpsc::Sender<bool>),
    Close(mpsc::Sender<()>),
}

pub(crate) struct Set {
    pub key: Arc<str>,
    pub value: Arc<str>,
    /// The file does not have the key, as far as what was written before went well: taken back, nothing of it is
    /// left to write.
    added: bool,
    /// The key was removed first, in the same wait: its item goes before this one comes.
    pub removed_first: bool,
}

/// What waits for one area and can still be changed.
#[derive(Default)]
struct Area {
    /// The one write that waits for each key, by its turn.
    keys: HashMap<Arc<str>, u64>,
    clear: Option<u64>,
}

#[derive(Default)]
struct Ops {
    /// By turn.
    ops: BTreeMap<u64, Op>,
    areas: HashMap<Partition, Area>,
    turn: u64,
    /// The writer has ended: nothing waits for it any more.
    ended: bool,
    /// The store is gone: the writer ends when nothing waits.
    no_more: bool,
}

impl Ops {
    fn push(&mut self, op: Op) -> u64 {
        self.turn += 1;
        self.ops.insert(self.turn, op);
        self.turn
    }

    fn area(&mut self, partition: &Partition) -> &mut Area {
        if !self.areas.contains_key(partition) {
            self.areas.insert(partition.clone(), Area::default());
        }
        self.areas.get_mut(partition).expect("just put in")
    }

    fn set(&mut self, partition: &Partition, key: &str, value: Arc<str>, added: bool) {
        let waiting = self.area(partition).keys.get(key).copied();
        let mut set = Set { key: key.into(), value, added, removed_first: false };
        if let Some(turn) = waiting {
            if let Some(Op::Set(_, waiting)) = self.ops.get_mut(&turn) {
                waiting.value = set.value;
                return;
            }
            self.ops.remove(&turn);
            (set.added, set.removed_first) = (false, true);
        }
        let key = set.key.clone();
        let turn = self.push(Op::Set(partition.clone(), set));
        self.area(partition).keys.insert(key, turn);
    }

    /// `healthy`: every write so far went well, so a key that was `added` is not in the file.
    fn remove(&mut self, partition: &Partition, key: &str, healthy: bool) {
        let Some(turn) = self.area(partition).keys.get(key).copied() else {
            let key: Arc<str> = key.into();
            let turn = self.push(Op::Remove(partition.clone(), key.clone()));
            self.area(partition).keys.insert(key, turn);
            return;
        };
        let (key, added) = match self.ops.get(&turn) {
            Some(Op::Set(_, set)) => (set.key.clone(), set.added),
            _ => return,
        };
        if added && healthy {
            self.ops.remove(&turn);
            self.area(partition).keys.remove(&key);
        } else {
            self.ops.insert(turn, Op::Remove(partition.clone(), key));
        }
    }

    fn clear(&mut self, partition: &Partition) {
        let area = std::mem::take(self.area(partition));
        for turn in area.keys.into_values().chain(area.clear) {
            self.ops.remove(&turn);
        }
        let turn = self.push(Op::Clear(partition.clone()));
        self.area(partition).clear = Some(turn);
    }

    /// One whose turn counts for every area: what comes after it waits apart from what came before.
    fn push_for_all(&mut self, op: Op) {
        let areas = std::mem::take(&mut self.areas);
        if matches!(op, Op::ClearAll(_)) {
            for turn in areas.into_values().flat_map(|area| area.keys.into_values().chain(area.clear)) {
                self.ops.remove(&turn);
            }
        }
        self.push(op);
    }
}

/// The queue between the store and its writer.
#[derive(Default)]
pub(crate) struct Waiting {
    ops: Mutex<Ops>,
    some: Condvar,
}

impl Waiting {
    fn lock(&self) -> MutexGuard<'_, Ops> {
        self.ops.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// False when the writer has ended.
    fn with(&self, add: impl FnOnce(&mut Ops)) -> bool {
        let mut ops = self.lock();
        if ops.ended {
            return false;
        }
        add(&mut ops);
        drop(ops);
        self.some.notify_one();
        true
    }

    pub(crate) fn set(&self, partition: &Partition, key: &str, value: Arc<str>, added: bool) {
        self.with(|ops| ops.set(partition, key, value, added));
    }

    pub(crate) fn remove(&self, partition: &Partition, key: &str, healthy: bool) {
        self.with(|ops| ops.remove(partition, key, healthy));
    }

    pub(crate) fn clear(&self, partition: &Partition) {
        self.with(|ops| ops.clear(partition));
    }

    pub(crate) fn push(&self, op: Op) -> bool {
        self.with(|ops| ops.push_for_all(op))
    }

    /// All that waits, in turn, once something does. `None` when nothing does and the store is gone.
    pub(crate) fn take(&self) -> Option<std::collections::btree_map::IntoValues<u64, Op>> {
        let mut ops = self.lock();
        while ops.ops.is_empty() {
            if ops.no_more {
                return None;
            }
            ops = self.some.wait(ops).unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        ops.areas.clear();
        Some(std::mem::take(&mut ops.ops).into_values())
    }

    /// The store is gone: what waits is still written, then the writer ends.
    pub(crate) fn no_more(&self) {
        self.lock().no_more = true;
        self.some.notify_one();
    }

    /// The writer ends: who waits for an answer hears that there is none.
    pub(crate) fn end(&self) {
        let mut ops = self.lock();
        ops.ended = true;
        ops.areas.clear();
        ops.ops.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(name: &str) -> Partition {
        Partition { top_site: name.into(), origin: name.into() }
    }

    fn text(ops: &Ops) -> Vec<String> {
        let one = |op: &Op| match op {
            Op::Set(p, set) => format!("{} {}={}{}", p.origin, set.key, set.value, if set.removed_first { " anew" } else { "" }),
            Op::Remove(p, key) => format!("{} -{key}", p.origin),
            Op::Clear(p) => format!("{} clear", p.origin),
            Op::ClearAll(_) => "clear all".into(),
            _ => "other".into(),
        };
        ops.ops.values().map(one).collect()
    }

    #[test]
    fn a_key_waits_once_and_in_its_place() {
        let (a, b, mut ops) = (site("a"), site("b"), Ops::default());
        ops.set(&a, "k", "1".into(), false);
        ops.set(&b, "k", "1".into(), false);
        ops.set(&a, "l", "1".into(), true);
        ops.set(&a, "k", "2".into(), false);
        assert_eq!(text(&ops), ["a k=2", "b k=1", "a l=1"]);
        ops.remove(&a, "k", true);
        ops.remove(&a, "l", true);
        assert_eq!(text(&ops), ["a -k", "b k=1"], "`l` was never on the disk");
        ops.set(&a, "k", "3".into(), true);
        assert_eq!(text(&ops), ["b k=1", "a k=3 anew"]);
        ops.remove(&a, "k", true);
        ops.remove(&a, "k", true);
        assert_eq!(text(&ops), ["b k=1", "a -k"]);
    }

    #[test]
    fn a_clear_takes_what_waits_for_its_area() {
        let (a, b, mut ops) = (site("a"), site("b"), Ops::default());
        for n in 0..3 {
            ops.set(&a, "k", n.to_string().into(), true);
            ops.set(&b, "k", n.to_string().into(), true);
            ops.clear(&a);
        }
        ops.set(&a, "l", "1".into(), true);
        assert_eq!(text(&ops), ["b k=2", "a clear", "a l=1"]);
        ops.push_for_all(Op::ClearAll(mpsc::channel().0));
        ops.set(&a, "k", "4".into(), true);
        assert_eq!(text(&ops), ["clear all", "a k=4"]);
    }

    #[test]
    fn what_was_asked_for_sees_the_writes_before_it_only() {
        let (a, mut ops) = (site("a"), Ops::default());
        ops.set(&a, "k", "1".into(), true);
        ops.push_for_all(Op::Flush(mpsc::channel().0));
        ops.set(&a, "k", "2".into(), false);
        ops.remove(&a, "k", true);
        assert_eq!(text(&ops), ["a k=1", "other", "a -k"]);
    }

    #[test]
    fn keys_that_come_and_go_leave_nothing() {
        let (a, mut ops) = (site("a"), Ops::default());
        for n in 0..1000 {
            ops.set(&a, &format!("k{n}"), "x".into(), true);
            ops.set(&a, &format!("k{n}"), "y".into(), false);
            ops.remove(&a, &format!("k{n}"), true);
        }
        assert!(text(&ops).is_empty());
        assert!(ops.areas[&a].keys.is_empty());
        ops.set(&a, "k", "x".into(), true);
        ops.remove(&a, "k", false);
        assert_eq!(text(&ops), ["a -k"], "after a write that failed the file may have it");
    }

    #[test]
    fn what_waits_is_still_taken_when_the_store_is_gone() {
        let waiting = Waiting::default();
        waiting.set(&site("a"), "k", "1".into(), true);
        waiting.no_more();
        assert_eq!(waiting.take().map(|taken| taken.count()), Some(1));
        assert!(waiting.take().is_none());
    }
}
