//! Image caching module
//!
//! Provides memory and disk caching for decoded images.

use std::num::NonZeroUsize;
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

/// Memory cache for decoded images
pub struct ImageCache {
    /// LRU cache of images
    cache: LruCache<Url, Arc<LoadedImage>>,

    /// Cache statistics
    stats: CacheStats,

    /// Maximum memory usage
    #[allow(dead_code)]
    max_memory: usize,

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
            max_memory: 256 * 1024 * 1024, // 256MB default
            changes: 0,
        }
    }

    /// Get an image from the cache
    pub fn get(&self, url: &Url) -> Option<Arc<LoadedImage>> {
        // Note: We use peek to avoid mutable borrow, but this means we don't
        // update LRU order. For a real implementation, we'd need interior mutability.
        self.cache.peek(url).cloned()
    }

    /// Insert an image into the cache
    pub fn insert(&mut self, url: Url, image: Arc<LoadedImage>) {
        self.changes += 1;
        self.cache.put(url, image);
        self.stats.count = self.cache.len();
    }

    /// How many times the cache changed so far: a number that moves whenever an image arrives,
    /// is evicted (inside a put) or is cleared, for a holder of layout built from the cache to
    /// tell whether it may be stale.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// Check if an image is in the cache
    pub fn contains(&self, url: &Url) -> bool {
        self.cache.contains(url)
    }

    /// Clear the cache
    pub fn clear(&mut self) {
        self.changes += 1;
        self.cache.clear();
        self.stats.count = 0;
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
        let pixels = (image.natural_width as usize) * (image.natural_height as usize);
        match &image.data {
            crate::ImageData::Static(_) => pixels * 4, // RGBA
            crate::ImageData::Animated(anim) => pixels * 4 * anim.frames.len(),
        }
    }

    /// Get all cached entries as (URL, image) pairs
    pub fn entries(&self) -> Vec<(Url, Arc<LoadedImage>)> {
        self.cache.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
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
}
