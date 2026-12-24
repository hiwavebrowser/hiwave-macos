//! When an IndexedDB transaction may start (https://w3c.github.io/IndexedDB/#transaction-scheduling),
//! for the transactions of one database. HiWave's rules are the spec's, a little stricter:
//!
//! - A `versionchange` transaction runs alone.
//! - Read-write transactions run one at a time, in creation order, whatever their scopes: each is
//!   one SQLite transaction on the database's one connection.
//! - Otherwise a transaction waits for every earlier unfinished one whose scope overlaps its own
//!   when either of the two writes. Read-only transactions with nothing to wait for run together.
//!
//! Creation order is kept, so no transaction can overtake an earlier one it conflicts with, and
//! nothing deadlocks: the earliest unfinished transaction can always start.

use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    ReadOnly,
    ReadWrite,
    VersionChange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Waiting,
    Running,
}

#[derive(Debug)]
struct Entry {
    id: u64,
    mode: Mode,
    scope: BTreeSet<String>,
    state: State,
}

/// The unfinished transactions of one database, in creation order.
#[derive(Debug, Default)]
pub struct Scheduler {
    entries: Vec<Entry>,
}

impl Scheduler {
    /// A new transaction, created now. Ids must be unique; finished ones may be reused.
    pub fn add(&mut self, id: u64, mode: Mode, scope: impl IntoIterator<Item = String>) {
        self.entries.push(Entry { id, mode, scope: scope.into_iter().collect(), state: State::Waiting });
    }

    /// The transaction committed or aborted.
    pub fn finish(&mut self, id: u64) {
        self.entries.retain(|e| e.id != id);
    }

    pub fn is_running(&self, id: u64) -> bool {
        self.entries.iter().any(|e| e.id == id && e.state == State::Running)
    }

    /// Start every waiting transaction that may start now; answers their ids, in creation order.
    pub fn start_ready(&mut self) -> Vec<u64> {
        let mut started = Vec::new();
        for i in 0..self.entries.len() {
            if self.entries[i].state != State::Waiting {
                continue;
            }
            // Entries are in creation order, so only earlier ones can block this one.
            let blocked = self.entries[..i].iter().any(|earlier| conflicts(earlier, &self.entries[i]));
            if !blocked {
                self.entries[i].state = State::Running;
                started.push(self.entries[i].id);
            }
        }
        started
    }
}

/// Whether `later` must wait for the unfinished `earlier`.
fn conflicts(earlier: &Entry, later: &Entry) -> bool {
    use Mode::*;
    match (earlier.mode, later.mode) {
        (VersionChange, _) | (_, VersionChange) => true,
        (ReadWrite, ReadWrite) => true,
        (ReadOnly, ReadOnly) => false,
        _ => !earlier.scope.is_disjoint(&later.scope),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn readers_run_together_and_a_writer_waits_for_overlapping_earlier_readers() {
        let mut s = Scheduler::default();
        s.add(1, Mode::ReadOnly, scope(&["a"]));
        s.add(2, Mode::ReadOnly, scope(&["a"]));
        s.add(3, Mode::ReadWrite, scope(&["a"]));
        s.add(4, Mode::ReadWrite, scope(&["b"]));
        assert_eq!(s.start_ready(), [1, 2]);
        s.finish(1);
        assert!(s.start_ready().is_empty(), "3 waits for reader 2; 4 waits for writer 3");
        s.finish(2);
        assert_eq!(s.start_ready(), [3]);
        s.finish(3);
        assert_eq!(s.start_ready(), [4]);
    }

    #[test]
    fn writers_run_one_at_a_time_in_creation_order_and_a_later_reader_waits_for_an_overlapping_writer() {
        let mut s = Scheduler::default();
        s.add(1, Mode::ReadWrite, scope(&["a"]));
        s.add(2, Mode::ReadWrite, scope(&["b"]));
        s.add(3, Mode::ReadOnly, scope(&["a"]));
        s.add(4, Mode::ReadOnly, scope(&["c"]));
        assert_eq!(s.start_ready(), [1, 4], "disjoint reader 4 runs beside writer 1");
        s.finish(1);
        assert_eq!(s.start_ready(), [2, 3]);
    }

    #[test]
    fn a_versionchange_runs_alone() {
        let mut s = Scheduler::default();
        s.add(1, Mode::ReadOnly, scope(&["a"]));
        s.add(2, Mode::VersionChange, scope(&["a", "b"]));
        s.add(3, Mode::ReadOnly, scope(&["z"]));
        assert_eq!(s.start_ready(), [1]);
        s.finish(1);
        assert_eq!(s.start_ready(), [2]);
        assert!(s.is_running(2));
        s.finish(2);
        assert_eq!(s.start_ready(), [3]);
    }
}
