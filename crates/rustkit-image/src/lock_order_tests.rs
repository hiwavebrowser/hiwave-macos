use super::*;

/// `cache`, then `response_urls`: a thread that waits for `cache` does not hold `response_urls`.
#[test]
fn recording_a_response_waits_for_the_cache_first() {
    let manager = ImageManager::new();
    let url = |n: usize| Url::parse(&format!("https://a.test/{n}")).unwrap();
    // Full, so that recording a new one looks at the cache.
    *manager.response_urls.write().unwrap() = (0..2048).map(|n| (url(n), Vec::new())).collect();
    std::thread::scope(|threads| {
        let reading = manager.cache.read().unwrap();
        threads.spawn(|| manager.cache.write().unwrap().clear());
        // Once a writer waits, no new reader gets in.
        while manager.cache.try_read().is_ok() {
            std::thread::yield_now();
        }
        threads.spawn(|| manager.record_response_urls(&url(5000), [url(5000)]));
        std::thread::sleep(Duration::from_millis(200));
        let free = manager.response_urls.try_write().is_ok();
        drop(reading);
        assert!(free, "response_urls is held by a thread that waits for the cache");
    });
    assert_eq!(manager.response_urls(&url(5000)), [url(5000)]);
}
