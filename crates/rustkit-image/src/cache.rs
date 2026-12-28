//! Image caching module
//!
//! Provides memory and disk caching for decoded images.

use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use lru::LruCache;
use url::Url;

use crate::LoadedImage;

/// Cache statistics
#[derive(Debug, Clone, Default)]
pub struct CacheStats {
    /// Number of cache hits
    pub hits: u64,

    /// Number of cache misses
    pub misses: u64,

    /// Current number of cached images
    pub count: usize,

    /// Estimated memory usage in bytes
    pub memory_bytes: usize,
}

impl CacheStats {
    /// Get the hit rate as a percentage
    pub fn hit_rate(&self) -> f64 {
        let total = self.hits + self.misses;
        if total == 0 {
            0.0
        } else {
            (self.hits as f64 / total as f64) * 100.0
        }
    }
}

struct Entry {
    image: Arc<LoadedImage>,
    bytes: usize,
    // A page may read pixels concurrently from the presenter and layout threads.
    current: AtomicBool,
}

/// Memory cache for decoded images
pub struct ImageCache {
    /// LRU cache of images
    cache: LruCache<Url, Entry>,

    /// Cache statistics
    stats: CacheStats,

    /// Maximum memory usage
    max_memory: usize,
    page_store: bool,

    /// Changes so far: each image put in (an eviction happens inside a put) and each clear
    /// ([`Self::changes`]).
    changes: u64,
}

impl ImageCache {
    /// Create a new cache with the given capacity
    pub fn new(capacity: usize) -> Self {
        Self {
            cache: LruCache::new(NonZeroUsize::new(capacity).unwrap_or(NonZeroUsize::new(1).unwrap())),
            stats: CacheStats::default(),
            max_memory: 256 * 1024 * 1024,
            page_store: false,
            changes: 0,
        }
    }

    /// Page stores also supply the pixels for painting. Only the reusable part can be
    /// discarded before the next document commits. Keep the existing entry count bound.
    pub(crate) fn begin_page(&mut self) {
        self.page_store = true;
        // Leave at most one eighth of the budget warm between documents. Prefer
        // images used by the outgoing document to older entries.
        if self.trim(self.max_memory / 8, true) {
            self.changes += 1;
        }
        for (_, entry) in self.cache.iter_mut() {
            *entry.current.get_mut() = false;
        }
    }

    fn lookup(&self, url: &Url) -> Option<&Entry> {
        let entry = self.cache.peek(url)?;
        if self.page_store && !entry.current.load(Ordering::Relaxed) {
            entry.current.store(true, Ordering::Relaxed);
        }
        Some(entry)
    }

    /// Get an image from the cache
    pub fn get(&self, url: &Url) -> Option<Arc<LoadedImage>> {
        self.lookup(url).map(|entry| entry.image.clone())
    }

    fn trim(&mut self, limit: usize, include_current: bool) -> bool {
        let before = self.cache.len();
        while self.stats.memory_bytes > limit && self.evict(include_current) {}
        self.stats.count = self.cache.len();
        before != self.stats.count
    }

    fn evict(&mut self, include_current: bool) -> bool {
        let Some((_, oldest)) = self.cache.peek_lru() else { return false };
        let removed = if oldest.current.load(Ordering::Relaxed) {
            let reusable = self.cache.iter().rev()
                .find(|(_, entry)| !entry.current.load(Ordering::Relaxed))
                .map(|(key, _)| key.clone());
            match reusable {
                Some(key) => self.cache.pop(&key),
                None if include_current => self.cache.pop_lru().map(|(_, entry)| entry),
                None => return false,
            }
        } else {
            self.cache.pop_lru().map(|(_, entry)| entry)
        };
        let Some(entry) = removed else { return false };
        self.stats.memory_bytes -= entry.bytes;
        true
    }

    /// Insert an image into the cache
    pub fn insert(&mut self, url: Url, image: Arc<LoadedImage>) {
        self.changes += 1;
        let bytes = Self::estimate_memory(&image);
        if let Some(old) = self.cache.pop(&url) {
            self.stats.memory_bytes -= old.bytes;
        }
        if self.page_store || bytes <= self.max_memory {
            let entry = Entry { image, bytes, current: AtomicBool::new(self.page_store) };
            if self.cache.len() == self.cache.cap().get() {
                self.evict(true);
            }
            self.cache.put(url, entry);
            self.stats.memory_bytes += bytes;
        }
        self.trim(self.max_memory, false);
    }

    /// How many times the cache changed so far: a number that moves whenever an image arrives,
    /// is evicted (inside a put) or is cleared, for a holder of layout built from the cache to
    /// tell whether it may be stale.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// Check if an image is in the cache
    pub fn contains(&self, url: &Url) -> bool {
        self.lookup(url).is_some()
    }

    /// Clear the cache
    pub fn clear(&mut self) {
        self.changes += 1;
        self.cache.clear();
        self.stats.count = 0;
        self.stats.memory_bytes = 0;
    }

    /// Get cache statistics
    pub fn stats(&self) -> CacheStats {
        self.stats.clone()
    }

    /// Record a cache hit
    pub fn record_hit(&mut self) {
        self.stats.hits += 1;
    }

    /// Record a cache miss
    pub fn record_miss(&mut self) {
        self.stats.misses += 1;
    }

    /// Estimate memory usage of a cached image
    pub fn estimate_memory(image: &LoadedImage) -> usize {
        match &image.data {
            crate::ImageData::Static(img) => img.data().len(),
            crate::ImageData::Animated(anim) => anim.frames.iter().map(|frame| frame.image.data().len()).sum(),
        }
    }

    /// Get all cached entries as (URL, image) pairs
    pub fn entries(&self) -> Vec<(Url, Arc<LoadedImage>)> {
        self.cache.iter().map(|(k, v)| (k.clone(), v.image.clone())).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cache_stats_hit_rate() {
        let stats = CacheStats {
            hits: 75,
            misses: 25,
            count: 10,
            memory_bytes: 1000,
        };
        assert!((stats.hit_rate() - 75.0).abs() < 0.001);
    }

    #[test]
    fn test_cache_stats_empty() {
        let stats = CacheStats::default();
        assert!((stats.hit_rate() - 0.0).abs() < 0.001);
    }

    fn raster(name: &str, width: u32) -> Arc<LoadedImage> {
        let url = Url::parse(&format!("https://image.test/{name}")).unwrap();
        Arc::new(LoadedImage::new(url, rustkit_codecs::RgbaImage::new(width, 1)))
    }

    #[test]
    fn pixel_budget_counts_each_frame_and_releases_replaced_pixels() {
        let mut cache = ImageCache::new(2);
        cache.max_memory = 20;
        let a = raster("a", 2);
        let b = raster("b", 2);
        let c = raster("c", 1);
        cache.insert(a.url.clone(), a.clone());
        cache.insert(b.url.clone(), b.clone());
        assert_eq!(cache.stats().memory_bytes, 16);
        let frames = [1, 2].map(|width| crate::AnimationFrame {
            image: rustkit_codecs::RgbaImage::new(width, 1),
            delay_ms: 10,
        });
        cache.insert(a.url.clone(), Arc::new(LoadedImage::animated(a.url.clone(), frames.into())));
        assert_eq!(cache.stats().memory_bytes, 20);
        cache.insert(c.url.clone(), c.clone());
        assert!(!cache.contains(&b.url));
        assert_eq!(cache.stats().memory_bytes, 16);
        cache.clear();
        assert_eq!((cache.stats().count, cache.stats().memory_bytes), (0, 0));
    }

    #[test]
    fn pixel_budget_trims_multiple_entries_before_the_count_limit() {
        let mut cache = ImageCache::new(10);
        cache.max_memory = 16;
        for name in ["a", "b", "c"] {
            let image = raster(name, 1);
            cache.insert(image.url.clone(), image);
        }
        let big = raster("big", 4);
        cache.insert(big.url.clone(), big.clone());
        assert_eq!(cache.stats().count, 1);
        assert!(cache.contains(&big.url));
        assert_eq!(cache.stats().memory_bytes, 16);
        assert_eq!(cache.changes(), 4);
    }

    #[test]
    fn page_pixels_survive_pressure_until_commit() {
        let mut cache = ImageCache::new(10);
        cache.max_memory = 64;
        cache.begin_page();
        let a = raster("a", 1);
        let b = raster("b", 1);
        cache.insert(a.url.clone(), a.clone());
        cache.insert(b.url.clone(), b.clone());
        cache.begin_page();
        assert!(cache.contains(&a.url));
        let large = raster("large", 17);
        cache.insert(large.url.clone(), large.clone());
        assert!(!cache.contains(&b.url));
        assert!(cache.get(&a.url).is_some());
        assert!(cache.get(&large.url).is_some());
        assert_eq!(cache.stats().memory_bytes, 72);
        let generation = cache.changes();
        cache.begin_page();
        assert_eq!(cache.changes(), generation + 1);
        assert!(cache.stats().memory_bytes <= 8);
        assert_eq!(large.natural_width, 17);
    }

    #[test]
    fn count_pressure_prefers_an_unused_image_over_an_older_reused_one() {
        let mut cache = ImageCache::new(2);
        cache.begin_page();
        let a = raster("a", 1);
        let b = raster("b", 2);
        let c = raster("c", 3);
        cache.insert(a.url.clone(), a.clone());
        cache.insert(b.url.clone(), b.clone());
        cache.begin_page();
        assert!(cache.get(&a.url).is_some());
        cache.insert(c.url.clone(), c.clone());
        assert!(cache.contains(&a.url));
        assert!(!cache.contains(&b.url));
        assert_eq!(cache.stats().memory_bytes, 16);
    }
}
