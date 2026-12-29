use std::collections::HashMap;
use std::sync::atomic::Ordering;

use crate::text::{FontCacheKey, FontLoader, LoadedFont, TopLevelSite, FONT_CACHE_MAX_BYTES};

impl FontLoader {
    pub(crate) fn evict_over_budget(
        loaded: &mut HashMap<FontCacheKey, LoadedFont>,
        keep_partition: &TopLevelSite,
    ) {
        let mut total: usize = loaded.values().map(|f| f.data.len()).sum();
        while total > FONT_CACHE_MAX_BYTES && loaded.len() > 1 {
            let victim = loaded
                .iter()
                .min_by_key(|(k, f)| (&k.partition == keep_partition, f.last_used.load(Ordering::Relaxed)))
                .map(|(k, _)| k.clone());
            let Some(victim) = victim else { break };
            if let Some(removed) = loaded.remove(&victim) {
                total = total.saturating_sub(removed.data.len());
            }
        }
    }

    /// Total bytes of loaded webfont payloads currently retained.
    pub fn loaded_bytes(&self) -> usize {
        self.loaded.read().unwrap().values().map(|f| f.data.len()).sum()
    }

    /// Drop all cached webfonts belonging to a partition (e.g. when its last view closes).
    pub fn evict_partition(&self, partition: &TopLevelSite) {
        self.loaded.write().unwrap().retain(|k, _| k.partition != *partition);
        self.failed.write().unwrap().retain(|k| k.partition != *partition);
    }
}
