use std::collections::{HashMap, HashSet};
use std::sync::{atomic::Ordering, Arc};

use crate::text::{FontCacheKey, FontLoader, LoadedFont, TopLevelSite, FONT_CACHE_MAX_BYTES};

/// The bytes the faces hold; a file several of them share counts once.
fn held_bytes(loaded: &HashMap<FontCacheKey, LoadedFont>) -> usize {
    let files: HashMap<_, usize> = loaded.values().map(|f| (Arc::as_ptr(&f.data), f.data.len())).collect();
    files.values().sum()
}

impl FontLoader {
    /// Give up faces, the longest unused first, until the budget holds: none of `declared`, the
    /// faces open documents declare, however many bytes those are.
    pub fn trim(&self, declared: &HashSet<FontCacheKey>) {
        let mut loaded = self.loaded.write().unwrap();
        while held_bytes(&loaded) > FONT_CACHE_MAX_BYTES {
            let spare = loaded.iter().filter(|(key, _)| !declared.contains(*key));
            let Some(victim) = spare.min_by_key(|(_, f)| f.last_used.load(Ordering::Relaxed)).map(|(k, _)| k.clone()) else {
                break;
            };
            loaded.remove(&victim);
            self.removals.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Changes whenever the set of `partition`'s faces does: its size, which only an insert and a
    /// removal move, with the count of removals.
    pub fn set_version(&self, partition: &TopLevelSite) -> (usize, u64) {
        let faces = self.loaded.read().unwrap().keys().filter(|key| key.partition == *partition).count();
        (faces, self.removals.load(Ordering::Relaxed))
    }

    /// How many faces are held as failed, whichever partition's: with [`Self::set_version`], what a face's
    /// state is read from.
    pub fn failed_count(&self) -> usize {
        self.failed.read().unwrap().len()
    }

    /// Whether [`Self::trim`] has anything to do.
    pub fn over_budget(&self) -> bool {
        self.loaded_bytes() > FONT_CACHE_MAX_BYTES
    }

    /// Total bytes of loaded webfont payloads currently retained.
    pub fn loaded_bytes(&self) -> usize {
        held_bytes(&self.loaded.read().unwrap())
    }

    /// Drop all cached webfonts belonging to a partition (e.g. when its last view closes).
    pub fn evict_partition(&self, partition: &TopLevelSite) {
        self.loaded.write().unwrap().retain(|k, _| k.partition != *partition);
        self.removals.fetch_add(1, Ordering::Relaxed);
        self.forget_failed(partition);
    }

    /// Let the partition's faces that failed be asked for again.
    pub fn forget_failed(&self, partition: &TopLevelSite) {
        self.failed.write().unwrap().retain(|k| k.partition != *partition);
    }
}
