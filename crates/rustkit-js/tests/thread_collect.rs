//! Thread-level collection controls (`rustkit_js::collect` and `rustkit_js::gc_collect_live_bytes`)
//! shared by both runtime builds.
use rustkit_js::JsRuntime;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

struct DropCount(Arc<AtomicUsize>);

impl Drop for DropCount {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn thread_collect_reclaims_unreachable_handles() {
    let mut rt = JsRuntime::new().unwrap();
    let dropped = Arc::new(AtomicUsize::new(0));
    let d = dropped.clone();
    rt.register_handle_function(
        "__makeHandle",
        0,
        Box::new(move |_| Some(Box::new(DropCount(d.clone())))),
    )
    .unwrap();
    rt.evaluate_script("var __h = __makeHandle();").unwrap();
    assert_eq!(dropped.load(Ordering::SeqCst), 0);

    rt.evaluate_script("__h = null;").unwrap();
    rustkit_js::collect();
    rustkit_js::collect();
    rt.evaluate_script("0").unwrap();
    assert_eq!(dropped.load(Ordering::SeqCst), 1, "collect() must reclaim unreachable host handles");
}

#[test]
fn gc_collect_live_bytes_collects_and_reports_bytes() {
    let mut rt = JsRuntime::new().unwrap();
    let dropped = Arc::new(AtomicUsize::new(0));
    let d = dropped.clone();
    rt.register_handle_function(
        "__makeHandle",
        0,
        Box::new(move |_| Some(Box::new(DropCount(d.clone())))),
    )
    .unwrap();
    rt.evaluate_script("var __h = __makeHandle();").unwrap();

    rt.evaluate_script("__h = null;").unwrap();
    assert!(rustkit_js::gc_collect_live_bytes().is_some());
    rt.evaluate_script("0").unwrap();
    assert_eq!(dropped.load(Ordering::SeqCst), 1, "gc_collect_live_bytes() must reclaim unreachable host handles");

    drop(rt);
    // Collecting after the runtime is dropped must be a safe no-op.
    rustkit_js::collect();
    assert!(rustkit_js::gc_collect_live_bytes().is_some());
}
