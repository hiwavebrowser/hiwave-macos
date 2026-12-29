//! The order documents declare their `@font-face` rules in, whatever order the files arrive in:
//! where two faces of a family cover one character, the later rule wins.

use crate::text::{FontCacheKey, TopLevelSite};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

type Places = Arc<HashMap<FontCacheKey, usize>>;

/// Each partition's faces by their place in its document's sheets, and a version that moves when
/// any of them does.
#[derive(Default)]
pub struct FontRuleOrder(RwLock<(u64, HashMap<TopLevelSite, Places>)>);

impl FontRuleOrder {
    /// The faces a document of `partition` declares, in the order its sheets do. They come after the
    /// faces its other documents declared (a page and its frames share a partition), which keep
    /// their own order.
    pub fn set(&self, partition: &TopLevelSite, keys: Vec<FontCacheKey>) {
        // A key declared twice stands at its last place.
        let declared: HashMap<FontCacheKey, usize> = keys.into_iter().enumerate().map(|(i, k)| (k, i)).collect();
        let mut order = self.0.write().unwrap();
        let before = order.1.get(partition).cloned().unwrap_or_default();
        let mut others: Vec<_> = before.iter().filter(|(k, _)| !declared.contains_key(*k)).collect();
        others.sort_by_key(|(_, place)| **place);
        let mut own: Vec<_> = declared.iter().collect();
        own.sort_by_key(|(_, place)| **place);
        let places: HashMap<FontCacheKey, usize> =
            others.into_iter().chain(own).enumerate().map(|(i, (k, _))| (k.clone(), i)).collect();
        if *before != places {
            order.0 += 1;
            order.1.insert(partition.clone(), Arc::new(places));
        }
    }

    /// Changes whenever [`Self::set`] changed an order.
    pub fn version(&self) -> u64 {
        self.0.read().unwrap().0
    }

    /// `partition`'s faces by place.
    pub(crate) fn places(&self, partition: &TopLevelSite) -> Places {
        self.0.read().unwrap().1.get(partition).cloned().unwrap_or_default()
    }
}
