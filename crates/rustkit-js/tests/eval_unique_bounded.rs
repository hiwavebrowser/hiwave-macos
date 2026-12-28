//! IDLE-GROWTH follow-up (gc-external-bytes): a page that evaluates many different strings (`eval`,
//! `new Function`, string timers) must not pile up compiled code the collector cannot see. A
//! compiled script's source text and its code blocks' bytecode and tables are malloc outside the
//! collector's boxes; the collector ran only when its boxes passed the threshold, so that malloc,
//! several times the boxes' size, piled up in between. Here the floor is 2 MiB (the app's is 64):
//! live memory must stay within a few thresholds however many scripts are evaluated. The policy is
//! read once per process, so this is the only test in its binary and sets it first.

#![cfg(feature = "boa")]
use rustkit_js::{JsRuntime, JsValue};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering};

static LIVE: AtomicIsize = AtomicIsize::new(0);
static PEAK: AtomicIsize = AtomicIsize::new(0);

struct Counting;
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let now = LIVE.fetch_add(l.size() as isize, Ordering::Relaxed) + l.size() as isize;
        PEAK.fetch_max(now, Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size() as isize, Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static A: Counting = Counting;

#[test]
fn evaluating_many_different_strings_stays_bounded() {
    assert_eq!(
        std::env::var_os("HIWAVE_GC_POLICY"),
        None,
        "run this test without the policy in the environment"
    );
    // SAFETY: the only test in this binary; nothing else reads the environment concurrently.
    unsafe { std::env::set_var("HIWAVE_GC_POLICY", "1.5,2") };
    let mut rt = JsRuntime::new().unwrap();
    let eval = |rt: &mut JsRuntime, i: usize| {
        // Unique text each time: a page's `eval` of generated code, or `new Function` per call.
        let v = rt
            .evaluate_script(&format!(
                "(function f{i}(a) {{ var s = 'call {i}'; return a + s.length + {i}; }})(1)"
            ))
            .unwrap();
        assert!(matches!(v, JsValue::Number(_)));
    };
    for i in 0..2000 {
        eval(&mut rt, i); // warm up and pass the first collections.
    }
    let base = LIVE.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    for i in 2000..12000 {
        eval(&mut rt, i);
    }
    let grew = PEAK.load(Ordering::Relaxed) - base;
    eprintln!(
        "peak growth over 10000 unique evals: {} KiB, {} collections",
        grew >> 10,
        boa_gc::work_counts().collections
    );
    // With the compiled code counted, a collection runs about every 2-3 MiB of it.
    assert!(
        grew < 8 << 20,
        "10000 unique evals raised live memory by {} KiB at peak",
        grew >> 10
    );
}
