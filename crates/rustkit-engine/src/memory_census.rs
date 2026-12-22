//! The memory census: what one page's engine keeps alive, for the navigation memory runs and
//! tests. Test builds only (`live-counts`); the app has no such command.

use super::*;
use rustkit_flight::live;

/// What is alive now, by kind.
#[derive(Clone, Debug, Default)]
pub struct MemoryCensus {
    /// `rustkit_flight::live`'s counts for the whole process, by name.
    pub live: Vec<(&'static str, i64)>,
    /// The page thread's garbage-collected heap, and the size at which it next collects.
    pub gc_heap_bytes: usize,
    pub gc_threshold_bytes: usize,
    /// Decoded images in the engine's cache, and their pixels' bytes.
    pub images: usize,
    pub image_bytes: usize,
    /// Parsed SVG images in the engine's cache.
    pub svgs: usize,
}

impl Engine {
    /// Count what is alive, after a full collection when `collect` is set.
    pub fn memory_census(&self, collect: bool) -> MemoryCensus {
        if collect {
            // Two: the first frees the scripts' objects, whose handles the second then finds loose.
            for _ in 0..2 {
                let _ = rustkit_js::gc_collect_live_bytes();
            }
        }
        let (gc_heap_bytes, gc_threshold_bytes) = rustkit_js::gc_heap_bytes();
        let images = self.lctx.image_manager.get_all_cached();
        MemoryCensus {
            live: live::KINDS.iter().map(|(what, name)| (*name, live::total(*what))).collect(),
            gc_heap_bytes,
            gc_threshold_bytes,
            images: images.len(),
            image_bytes: images.iter().map(|(_, i)| rustkit_image::ImageCache::estimate_memory(i)).sum(),
            svgs: self.lctx.svg_cache.borrow().len(),
        }
    }
}
