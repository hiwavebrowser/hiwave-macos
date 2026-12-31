use std::collections::HashSet;
use std::sync::atomic::Ordering;

use crate::text::{FontCacheKey, FontLoader, TopLevelSite, FONT_CACHE_MAX_BYTES};

impl FontLoader {
    /// Give up faces, the longest unused first, until the budget holds: none of `declared`, the
    /// faces open documents declare, however many bytes those are.
    pub fn trim(&self, declared: &HashSet<FontCacheKey>) {
        let mut loaded = self.loaded.write().unwrap();
        let mut total: usize = loaded.values().map(|f| f.data.len()).sum();
        while total > FONT_CACHE_MAX_BYTES {
            let spare = loaded.iter().filter(|(key, _)| !declared.contains(*key));
            let Some(victim) = spare.min_by_key(|(_, f)| f.last_used.load(Ordering::Relaxed)).map(|(k, _)| k.clone()) else {
                break;
            };
            total -= loaded.remove(&victim).map_or(0, |f| f.data.len());
            self.removals.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Changes whenever the set of `partition`'s faces does: its size, which only an insert and a
    /// removal move, with the count of removals.
    pub fn set_version(&self, partition: &TopLevelSite) -> (usize, u64) {
        let faces = self.loaded.read().unwrap().keys().filter(|key| key.partition == *partition).count();
        (faces, self.removals.load(Ordering::Relaxed))
    }

    /// Whether [`Self::trim`] has anything to do.
    pub fn over_budget(&self) -> bool {
        self.loaded_bytes() > FONT_CACHE_MAX_BYTES
    }

    /// Total bytes of loaded webfont payloads currently retained.
    pub fn loaded_bytes(&self) -> usize {
        self.loaded.read().unwrap().values().map(|f| f.data.len()).sum()
    }

    /// Drop all cached webfonts belonging to a partition (e.g. when its last view closes).
    pub fn evict_partition(&self, partition: &TopLevelSite) {
        self.loaded.write().unwrap().retain(|k, _| k.partition != *partition);
        self.removals.fetch_add(1, Ordering::Relaxed);
        self.failed.write().unwrap().retain(|k| k.partition != *partition);
    }
}
