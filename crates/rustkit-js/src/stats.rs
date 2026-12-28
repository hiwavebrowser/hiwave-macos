//! Engine-level collector controls, locale setter, and diagnostic counters (Boa implementation and no-engine fallbacks).
use crate::types::GcWork;

/// Force a full garbage collection on the current thread.
pub fn collect() {
    {
        crate::sg_backend::collect_thread_heaps();
    }
}

/// Current live bytes and collection threshold on the current thread (`(0, 0)` without a GC engine).
pub fn heap_threshold() -> (usize, usize) {
    {
        (0, 0)
    }
}

/// The locale the engine's Intl answers `DefaultLocale ( )` with, for every context of the process (`en-US` until set; the embedder
/// maps the host's locale itself: rustkit-common's `host_intl_locale`). `false`, and no change, for a tag that is not a well-formed
/// locale identifier, and with the engine built without Boa.
pub fn set_intl_default_locale(tag: &str) -> bool {
    {
        crate::sg_backend::convert::set_default_locale(tag)
    }
}

/// Without the Boa engine there is nothing to report.
pub fn vm_stats_report() -> String {
    crate::sg_backend::counters::vm_stats_report()
}

/// Units of JavaScript work this thread has run on Striped Gorilla.
pub fn work_units() -> u64 {
    crate::sg_backend::counters::work_units()
}

/// P4 work counters on Striped Gorilla.
pub fn bytecode_ops() -> Option<u64> {
    crate::sg_backend::counters::bytecode_ops()
}

/// P4 work counters part 2 on Striped Gorilla.
pub fn gc_work() -> Option<GcWork> {
    crate::sg_backend::counters::gc_work()
}

/// P4 work counters: one full collection now, with the work counters on, and the bytes it left
/// alive (this thread's live GC heap); `None` with the counters off. A harness runs it once at its
/// end (jsbench after its iterations, parity-capture through the engine) after reading its other
/// counters: what a page or program keeps alive is what is still alive then.
pub fn gc_final_live_bytes() -> Option<u64> {
    bytecode_ops()?;
    gc_collect_live_bytes()
}

/// One full collection on this thread now, and the bytes it left alive (SG heap).
pub fn gc_collect_live_bytes() -> Option<u64> {
    Some(crate::sg_backend::collect_thread_heaps())
}

/// SG opcode count by name when `RUSTKIT_VM_STATS=1`.
pub fn vm_stats_opcode_count(name: &str) -> Option<u64> {
    crate::sg_backend::counters::vm_stats_opcode_count(name)
}

/// SG non-zero opcode counts on this thread when work counters or vm-stats are enabled.
pub fn vm_stats_opcodes() -> Option<Vec<(&'static str, u64)>> {
    crate::sg_backend::counters::vm_stats_opcodes()
}

/// Without the Boa engine there are no counters.
pub fn vm_stats_ic_misses() -> Option<Vec<(&'static str, u64)>> {
    None
}

/// Without the Boa engine there are no caches.
pub fn vm_stats_ic_list_lookups() -> u64 {
    0
}

/// Without the Boa engine there are no caches.
pub fn vm_stats_get_by_name_misses() -> u64 {
    0
}

/// Without the Boa engine there are no caches.
pub fn vm_stats_get_by_name_handle_clones() -> u64 {
    0
}

/// Without the Boa engine there are no caches.
pub fn vm_stats_ic_mono_weak_checks() -> u64 {
    0
}

/// Without the Boa engine nothing is counted.
#[doc(hidden)]
pub fn regexp_exec_result_counts() -> (u64, u64) {
    (0, 0)
}

/// Without the Boa engine nothing is matched here.
#[doc(hidden)]
pub fn regexp_polls() -> u64 {
    0
}

/// Without the Boa engine nothing is compiled here.
pub fn regexp_compile_count() -> u64 {
    0
}

pub fn set_interrupt_diag(_hook: Option<fn(&'static str, &'static str, &'static str)>) {}

pub fn set_host_stack_diag(_hook: Option<fn(usize, &str, &str)>) {}

pub fn set_host_stack_armed(_on: bool) {}

pub fn set_host_stack_first_mark(_mark: Option<usize>) {}

