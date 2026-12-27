//! Engine-level collector controls, locale setter, and diagnostic counters (Boa implementation and no-engine fallbacks).
use crate::types::GcWork;

/// Force a full garbage collection on the current thread.
pub fn collect() {
    #[cfg(feature = "boa")]
    {
        boa_engine::gc::force_collect();
    }
    #[cfg(feature = "sg")]
    {
        crate::sg_backend::collect_thread_heaps();
    }
}

/// Current live bytes and collection threshold on the current thread (`(0, 0)` without a GC engine).
pub fn heap_threshold() -> (usize, usize) {
    #[cfg(feature = "boa")]
    {
        boa_engine::gc::heap_threshold()
    }
    #[cfg(not(feature = "boa"))]
    {
        (0, 0)
    }
}

/// The locale the engine's Intl answers `DefaultLocale ( )` with, for every context of the process (`en-US` until set; the embedder
/// maps the host's locale itself: rustkit-common's `host_intl_locale`). `false`, and no change, for a tag that is not a well-formed
/// locale identifier, and with the engine built without Boa.
pub fn set_intl_default_locale(tag: &str) -> bool {
    #[cfg(feature = "boa")]
    {
        boa_engine::builtins::intl::set_default_locale(tag)
    }
    #[cfg(feature = "sg")]
    {
        crate::sg_backend::convert::set_default_locale(tag)
    }
    #[cfg(not(any(feature = "boa", feature = "sg")))]
    {
        let _ = tag;
        false
    }
}

/// HIWAVE PATCH (vm-stats): the interpreter's counters as text (opcode counts, inline-cache misses
/// by site, receiver kind and identifier-like property name), collected when `RUSTKIT_VM_STATS=1` is
/// set in the environment; empty otherwise. Diagnostic only.
#[cfg(feature = "boa")]
pub fn vm_stats_report() -> String {
    boa_engine::vm_stats::report()
}

/// Without the Boa engine there is nothing to report.
#[cfg(all(not(feature = "boa"), feature = "sg"))]
pub fn vm_stats_report() -> String {
    crate::sg_backend::counters::vm_stats_report()
}

/// Without the Boa or SG engine there is nothing to report.
#[cfg(not(any(feature = "boa", feature = "sg")))]
pub fn vm_stats_report() -> String {
    String::new()
}

/// Units of JavaScript work this thread has run (HIWAVE PATCH (work count): one per function call
/// and one per loop back-edge), wrapping. The same script on the same input counts the same units on
/// any machine, so a capture's script budget can be charged in them (CAPTURE-SCRIPT-BUDGET).
#[cfg(feature = "boa")]
pub fn work_units() -> u64 {
    boa_engine::vm_stats::work_units()
}

/// Units of JavaScript work this thread has run on Striped Gorilla.
#[cfg(all(not(feature = "boa"), feature = "sg"))]
pub fn work_units() -> u64 {
    crate::sg_backend::counters::work_units()
}

/// Without the Boa or SG engine no script runs.
#[cfg(not(any(feature = "boa", feature = "sg")))]
pub fn work_units() -> u64 {
    0
}

/// P4 work counters: bytecode ops this thread has run, wrapping (take the difference of two
/// readings), with `RUSTKIT_WORK_COUNTERS=1` (or `RUSTKIT_VM_STATS=1`); `None` with the counters
/// off. HIWAVE PATCH (work counters) in Boa.
#[cfg(feature = "boa")]
pub fn bytecode_ops() -> Option<u64> {
    boa_engine::vm_stats::opcodes_run()
}

/// P4 work counters on Striped Gorilla.
#[cfg(all(not(feature = "boa"), feature = "sg"))]
pub fn bytecode_ops() -> Option<u64> {
    crate::sg_backend::counters::bytecode_ops()
}

/// Without the Boa or SG engine there are no counters.
#[cfg(not(any(feature = "boa", feature = "sg")))]
pub fn bytecode_ops() -> Option<u64> {
    None
}

/// P4 work counters part 2: the garbage collector's work on this thread so far, with the work
/// counters on (as [`bytecode_ops`]); `None` with them off. HIWAVE PATCH (work counters) in boa_gc.
#[cfg(feature = "boa")]
pub fn gc_work() -> Option<GcWork> {
    bytecode_ops()?;
    let w = boa_engine::gc::work_counts();
    Some(GcWork {
        allocations: w.allocations,
        allocated_bytes: w.allocated_bytes,
        collections: w.collections,
        survivor_bytes: w.survivor_bytes,
        peak_survivor_bytes: w.peak_survivor_bytes,
    })
}

/// P4 work counters part 2 on Striped Gorilla.
#[cfg(all(not(feature = "boa"), feature = "sg"))]
pub fn gc_work() -> Option<GcWork> {
    crate::sg_backend::counters::gc_work()
}

/// Without the Boa or SG engine there are no counters.
#[cfg(not(any(feature = "boa", feature = "sg")))]
pub fn gc_work() -> Option<GcWork> {
    None
}

/// P4 work counters: one full collection now, with the work counters on, and the bytes it left
/// alive (this thread's live GC heap); `None` with the counters off. A harness runs it once at its
/// end (jsbench after its iterations, parity-capture through the engine) after reading its other
/// counters: what a page or program keeps alive is what is still alive then.
pub fn gc_final_live_bytes() -> Option<u64> {
    bytecode_ops()?;
    gc_collect_live_bytes()
}

/// One full collection on this thread now, and the bytes it left alive (boa_gc's own count, HIWAVE
/// PATCH (work counters), kept whatever the flag). For [`gc_final_live_bytes`] and the engine's
/// final collection, which gate it on their own flags; `None` without the Boa engine.
#[cfg(feature = "boa")]
pub fn gc_collect_live_bytes() -> Option<u64> {
    let before = boa_engine::gc::work_counts().survivor_bytes;
    boa_engine::gc::force_collect();
    Some(boa_engine::gc::work_counts().survivor_bytes.wrapping_sub(before))
}

/// One full collection on this thread now, and the bytes it left alive (SG heap).
#[cfg(feature = "sg")]
pub fn gc_collect_live_bytes() -> Option<u64> {
    Some(crate::sg_backend::collect_thread_heaps())
}

/// Without a GC engine there is no collector.
#[cfg(not(any(feature = "boa", feature = "sg")))]
pub fn gc_collect_live_bytes() -> Option<u64> {
    None
}

/// HIWAVE PATCH (vm-stats): how many times the opcode named `name` ran on this thread, with
/// `RUSTKIT_VM_STATS=1`; `None` when the counters are off or `name` is no opcode. Diagnostic only.
#[cfg(feature = "boa")]
pub fn vm_stats_opcode_count(name: &str) -> Option<u64> {
    boa_engine::vm_stats::opcode_count(name)
}

/// SG opcode count by name when `RUSTKIT_VM_STATS=1`.
#[cfg(all(not(feature = "boa"), feature = "sg"))]
pub fn vm_stats_opcode_count(name: &str) -> Option<u64> {
    crate::sg_backend::counters::vm_stats_opcode_count(name)
}

/// Without the Boa or SG engine there are no counters.
#[cfg(not(any(feature = "boa", feature = "sg")))]
pub fn vm_stats_opcode_count(_name: &str) -> Option<u64> {
    None
}

/// HIWAVE PATCH (sg-bench): every non-zero `(opcode_name, count)` on this thread when work
/// counters or vm-stats are enabled; `None` when counters are off.
#[cfg(feature = "boa")]
pub fn vm_stats_opcodes() -> Option<Vec<(&'static str, u64)>> {
    boa_engine::vm_stats::opcodes_snapshot()
}

/// SG non-zero opcode counts on this thread when work counters or vm-stats are enabled.
#[cfg(all(not(feature = "boa"), feature = "sg"))]
pub fn vm_stats_opcodes() -> Option<Vec<(&'static str, u64)>> {
    crate::sg_backend::counters::vm_stats_opcodes()
}

/// Without the Boa or SG engine there are no counters.
#[cfg(not(any(feature = "boa", feature = "sg")))]
pub fn vm_stats_opcodes() -> Option<Vec<(&'static str, u64)>> {
    None
}

/// HIWAVE PATCH (sg-bench): inline-cache misses summed by site on this thread when
/// `RUSTKIT_VM_STATS=1`; `None` when vm-stats is off.
#[cfg(feature = "boa")]
pub fn vm_stats_ic_misses() -> Option<Vec<(&'static str, u64)>> {
    boa_engine::vm_stats::ic_misses_by_site()
}

/// Without the Boa engine there are no counters.
#[cfg(not(feature = "boa"))]
pub fn vm_stats_ic_misses() -> Option<Vec<(&'static str, u64)>> {
    None
}

/// The interpreter's code-block flags that are not one bit or share a bit with another, and how
/// many flags there are (two patches once took the same bits). Tests.
#[cfg(feature = "boa")]
#[doc(hidden)]
pub fn code_block_flag_clashes() -> (Vec<&'static str>, usize) {
    boa_engine::vm::code_block_flag_clashes()
}

/// HIWAVE PATCH (func-env-alloc): the eval-added lists function environments made on this thread so
/// far (a call with no direct eval makes none). Tests.
#[cfg(feature = "boa")]
#[doc(hidden)]
pub fn function_env_eval_lists_made() -> u64 {
    boa_engine::environments::eval_lists_made()
}

/// HIWAVE PATCH (ic-mono): inline-cache lookups that walked an entry list so far in this process,
/// counted with `RUSTKIT_VM_STATS=1` (a monomorphic hit does not walk it). Tests.
#[cfg(feature = "boa")]
pub fn vm_stats_ic_list_lookups() -> u64 {
    boa_engine::vm_stats::ic_list_lookups()
}

/// Without the Boa engine there are no caches.
#[cfg(not(feature = "boa"))]
pub fn vm_stats_ic_list_lookups() -> u64 {
    0
}

/// HIWAVE PATCH (ic-proto-chain): `GetPropertyByName` inline-cache misses so far in this process,
/// counted with `RUSTKIT_VM_STATS=1`. Tests.
#[cfg(feature = "boa")]
pub fn vm_stats_get_by_name_misses() -> u64 {
    boa_engine::vm_stats::get_by_name_misses()
}

/// Without the Boa engine there are no caches.
#[cfg(not(feature = "boa"))]
pub fn vm_stats_get_by_name_misses() -> u64 {
    0
}

/// HIWAVE PATCH (ic-hit-handle): `GetPropertyByName` reads that cloned the receiver's register
/// so far in this process, counted with `RUSTKIT_VM_STATS=1`. Tests.
#[cfg(feature = "boa")]
pub fn vm_stats_get_by_name_handle_clones() -> u64 {
    boa_engine::vm_stats::get_by_name_handle_clones()
}

/// Without the Boa engine there are no caches.
#[cfg(not(feature = "boa"))]
pub fn vm_stats_get_by_name_handle_clones() -> u64 {
    0
}

/// HIWAVE PATCH (ic-mono-epoch): monomorphic inline-cache hits that checked their shape's weak
/// reference so far in this process, counted with `RUSTKIT_VM_STATS=1`. Tests.
#[cfg(feature = "boa")]
pub fn vm_stats_ic_mono_weak_checks() -> u64 {
    boa_engine::vm_stats::ic_mono_weak_checks()
}

/// Without the Boa engine there are no caches.
#[cfg(not(feature = "boa"))]
pub fn vm_stats_ic_mono_weak_checks() -> u64 {
    0
}

/// HIWAVE PATCH (regex-exec-result): in this process, `(allocations, one-at-a-time property
/// definitions)` that `RegExp.prototype.exec` made building its result objects. Tests.
#[cfg(feature = "boa")]
#[doc(hidden)]
pub fn regexp_exec_result_counts() -> (u64, u64) {
    boa_engine::vm_stats::regexp_exec_result_counts()
}

/// Without the Boa engine nothing is counted.
#[cfg(not(feature = "boa"))]
#[doc(hidden)]
pub fn regexp_exec_result_counts() -> (u64, u64) {
    (0, 0)
}

/// How many times a regular expression match has read the interrupt word in this process: once for every few
/// thousand steps of the matcher. Tests.
#[cfg(feature = "boa")]
#[doc(hidden)]
pub fn regexp_polls() -> u64 {
    boa_engine::vm_stats::regexp_polls()
}

/// Without the Boa engine nothing is matched here.
#[cfg(not(feature = "boa"))]
#[doc(hidden)]
pub fn regexp_polls() -> u64 {
    0
}

/// How many times a regular expression pattern has been compiled to a matcher in this process (a
/// regex literal evaluated again, `new RegExp(...)`, `RegExp.prototype.compile`). Diagnostic and tests.
#[cfg(feature = "boa")]
pub fn regexp_compile_count() -> u64 {
    boa_engine::vm_stats::regexp_compiles()
}

/// Without the Boa engine nothing is compiled here.
#[cfg(not(feature = "boa"))]
pub fn regexp_compile_count() -> u64 {
    0
}

/// Install the function Boa calls when an interrupt path fires. A null hook
/// leaves those paths silent. The hook itself decides whether to write.
#[cfg(feature = "boa")]
pub fn set_interrupt_diag(hook: Option<boa_engine::interrupt_diag::InterruptDiag>) {
    boa_engine::interrupt_diag::set_interrupt_diag(hook);
}

#[cfg(not(feature = "boa"))]
pub fn set_interrupt_diag(_hook: Option<fn(&'static str, &'static str, &'static str)>) {}

/// Install the function Boa calls the first time a host-reentry climb crosses
/// 256, 512, or 1000. A null hook leaves the climb silent.
#[cfg(feature = "boa")]
pub fn set_host_stack_diag(hook: Option<boa_engine::host_stack::HostStackDiag>) {
    boa_engine::host_stack::set_host_stack_diag(hook);
}

#[cfg(not(feature = "boa"))]
pub fn set_host_stack_diag(_hook: Option<fn(usize, &str, &str)>) {}

/// Record host-reentry names only while this is set.
#[cfg(feature = "boa")]
pub fn set_host_stack_armed(on: bool) {
    boa_engine::host_stack::set_host_stack_armed(on);
}

#[cfg(not(feature = "boa"))]
pub fn set_host_stack_armed(_on: bool) {}

/// Move the first host-stack log mark. `None` restores 256.
#[cfg(feature = "boa")]
pub fn set_host_stack_first_mark(mark: Option<usize>) {
    boa_engine::host_stack::set_host_stack_first_mark(mark);
}

#[cfg(not(feature = "boa"))]
pub fn set_host_stack_first_mark(_mark: Option<usize>) {}

/// `depth=`, the host depth, both configured limits, and the deepest frame
/// count since this script started.
///
/// The interrupt log appends this. The check records it on the thread
/// because the interrupt hook has no context.
#[cfg(feature = "boa")]
#[must_use]
pub fn recursion_depth_log() -> String {
    let sample = boa_engine::vm::recursion_sample();
    format!(
        "depth={} host_depth={} recursion_limit={} host_limit={} max_depth={}",
        sample.frames, sample.host, sample.recursion_limit, sample.host_limit, sample.max_frames
    )
}
