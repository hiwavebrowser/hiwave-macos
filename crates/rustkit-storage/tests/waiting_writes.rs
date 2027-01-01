//! What a page writes faster than the disk takes it. Its own program: it counts what the process allocates.

use rustkit_storage::{LocalStore, Partition};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes to the system's allocator with what it came with.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        PEAK.fetch_max(LIVE.fetch_add(layout.size(), Relaxed) + layout.size(), Relaxed);
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        System.dealloc(at, layout)
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[test]
fn a_key_written_again_and_again_waits_with_its_last_value() {
    let dir = tempfile::tempdir().unwrap();
    let store = LocalStore::open(dir.path()).unwrap();
    let site = Partition { top_site: "https://a.test".into(), origin: "https://a.test".into() };
    let values = ["a".repeat(1 << 20), "b".repeat(1 << 20)];
    let before = LIVE.load(Relaxed);
    PEAK.store(before, Relaxed);
    for n in 0..401 {
        store.set(&site, "k", values[n % 2].as_str());
    }
    let peak = (PEAK.load(Relaxed) - before) >> 20;
    assert!(store.flush(Duration::from_secs(60)));
    assert!(store.load(&site).unwrap() == [("k".to_string(), values[0].clone())], "the last one is kept");
    assert!(peak < 40, "{peak} MiB waited");
}
