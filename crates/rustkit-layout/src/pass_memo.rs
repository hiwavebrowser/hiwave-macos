//! PASS-MEMO (TEXT-RELAYOUT): a content-keyed memo that keeps what its owner's last pass used.
//!
//! A relayout lays the whole document out again and builds its display list again. Text that did
//! not change wraps and shapes to the same lines, so its wrap ([`crate::text::TextShaper`]'s
//! `wrap_text_lines`) and its painted line runs (`shape_line`) are kept here between passes. The
//! bounded shaped-text memo below them cannot do this for a big page: a pass over more text than
//! its budget laps it (census2x's 2.6M-character text page re-shaped everything on every change,
//! about 18 s each).
//!
//! The rule is per owner (a view, named by the engine): [`PassMemo::begin`] starts the owner's
//! pass; an entry the pass uses (a hit or a new one) is kept for the next pass, and one the pass
//! did not use is dropped at the begin after it. So a page's working set is held however large it
//! is, and nothing outlives the pass after its last use. Owners do not evict each other (an
//! iframe's layout between two of its parent's keeps the parent's entries). An owner not begun
//! for `IDLE_BEGINS` begins of others is dropped with all it held.
//!
//! The key is the call's whole input, compared in full: a lookup hashes the input, and an entry
//! answers only when every field equals (never the hash alone). With no begin at all (tests,
//! tools) everything lands in owner 0's current pass and is kept until the byte budget is
//! reached; past the budget new entries are not kept (nothing is evicted early).

use std::collections::HashMap;

/// Begins of other owners after which an owner that has not begun is dropped.
const IDLE_BEGINS: u64 = 4096;

struct Entry<K, V> {
    key: K,
    value: V,
    bytes: usize,
}

struct Passes<K, V> {
    cur: HashMap<u64, Vec<Entry<K, V>>>,
    prev: HashMap<u64, Vec<Entry<K, V>>>,
    cur_bytes: usize,
    prev_bytes: usize,
    last_begin: u64,
}

impl<K, V> Default for Passes<K, V> {
    fn default() -> Self {
        Passes {
            cur: HashMap::new(),
            prev: HashMap::new(),
            cur_bytes: 0,
            prev_bytes: 0,
            last_begin: 0,
        }
    }
}

pub(crate) struct PassMemo<K, V> {
    owners: HashMap<u64, Passes<K, V>>,
    current: u64,
    begins: u64,
    /// Bytes held, every owner's both passes.
    bytes: usize,
    budget: usize,
    hits: u64,
    misses: u64,
}

impl<K, V: Clone> PassMemo<K, V> {
    pub(crate) fn new(budget: usize) -> Self {
        PassMemo {
            owners: HashMap::new(),
            current: 0,
            begins: 0,
            bytes: 0,
            budget,
            hits: 0,
            misses: 0,
        }
    }

    /// `owner`'s next pass starts: what its last pass used is kept, what the one before used and
    /// the last did not is dropped.
    pub(crate) fn begin(&mut self, owner: u64) {
        self.begins += 1;
        self.current = owner;
        let begins = self.begins;
        let p = self.owners.entry(owner).or_default();
        self.bytes -= p.prev_bytes;
        p.prev = std::mem::take(&mut p.cur);
        p.prev_bytes = std::mem::replace(&mut p.cur_bytes, 0);
        p.last_begin = begins;
        if self.owners.len() > 1 {
            let mut freed = 0;
            self.owners.retain(|&o, p| {
                let keep = o == owner || begins - p.last_begin <= IDLE_BEGINS;
                if !keep {
                    freed += p.cur_bytes + p.prev_bytes;
                }
                keep
            });
            self.bytes -= freed;
        }
    }

    /// The value kept for the input hashed to `hash` whose key `matches`, if any; a hit from the
    /// last pass is carried into this one.
    pub(crate) fn get(&mut self, hash: u64, matches: impl Fn(&K) -> bool) -> Option<V> {
        let p = self.owners.entry(self.current).or_default();
        if let Some(e) = p
            .cur
            .get(&hash)
            .and_then(|b| b.iter().find(|e| matches(&e.key)))
        {
            self.hits += 1;
            return Some(e.value.clone());
        }
        if let Some(bucket) = p.prev.get_mut(&hash) {
            if let Some(i) = bucket.iter().position(|e| matches(&e.key)) {
                let e = bucket.swap_remove(i);
                if bucket.is_empty() {
                    p.prev.remove(&hash);
                }
                p.prev_bytes -= e.bytes;
                p.cur_bytes += e.bytes;
                let value = e.value.clone();
                p.cur.entry(hash).or_default().push(e);
                self.hits += 1;
                return Some(value);
            }
        }
        self.misses += 1;
        None
    }

    /// Keep `value` for `key` in this pass, unless the budget is spent.
    pub(crate) fn insert(&mut self, hash: u64, key: K, value: V, bytes: usize) {
        if self.bytes + bytes > self.budget {
            return;
        }
        let p = self.owners.entry(self.current).or_default();
        p.cur_bytes += bytes;
        self.bytes += bytes;
        p.cur
            .entry(hash)
            .or_default()
            .push(Entry { key, value, bytes });
    }

    /// Hits and misses since the thread started.
    pub(crate) fn counts(&self) -> (u64, u64) {
        (self.hits, self.misses)
    }

    /// Bytes held by every owner.
    #[cfg(test)]
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }

    /// Forget everything (tests).
    #[cfg(test)]
    pub(crate) fn clear(&mut self) {
        self.owners.clear();
        self.bytes = 0;
    }
}
