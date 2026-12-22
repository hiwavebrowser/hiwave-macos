//! HIWAVE PATCH (concat-work): what joining strings copies, counted per thread while
//! [`count_concat_work`] is on. The same script copies the same bytes on any machine.

use crate::JsStr;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

/// A result this long (in code units) counts as long in [`ConcatWork`].
pub const LONG_RESULT: usize = 256;

/// The joins one thread has made since counting began.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ConcatWork {
    /// Joins made.
    pub joins: u64,
    /// Bytes written into their results.
    pub copied_bytes: u64,
    /// Joins whose result has [`LONG_RESULT`] code units or more.
    pub long_joins: u64,
    /// In those, the bytes of the longest piece: what a loop appending to a string copies again.
    pub recopied_bytes: u64,
}

static ON: AtomicBool = AtomicBool::new(false);

thread_local! {
    static WORK: Cell<ConcatWork> = const {
        Cell::new(ConcatWork { joins: 0, copied_bytes: 0, long_joins: 0, recopied_bytes: 0 })
    };
}

/// Starts counting, on every thread, for the life of the process.
pub fn count_concat_work() {
    ON.store(true, Ordering::Relaxed);
}

/// This thread's count so far; zeros unless counting is on.
#[must_use]
pub fn concat_work() -> ConcatWork {
    WORK.with(Cell::get)
}

/// A join that copied every piece into a new string of `total` code units, `unit` bytes each.
#[inline]
pub(crate) fn joined(strings: &[JsStr<'_>], total: usize, unit: usize) {
    if ON.load(Ordering::Relaxed) {
        let longest = strings.iter().map(JsStr::len).max().unwrap_or(0);
        add(total, total * unit, longest * unit);
    }
}

#[cold]
fn add(total: usize, copied: usize, recopied: usize) {
    WORK.with(|cell| {
        let mut work = cell.get();
        work.joins = work.joins.wrapping_add(1);
        work.copied_bytes = work.copied_bytes.wrapping_add(copied as u64);
        if total >= LONG_RESULT {
            work.long_joins = work.long_joins.wrapping_add(1);
            work.recopied_bytes = work.recopied_bytes.wrapping_add(recopied as u64);
        }
        cell.set(work);
    });
}
