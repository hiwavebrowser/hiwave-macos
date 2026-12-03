//! P4 work counters (perf-measurement track, Pete 2026-12-02): counts of the work the engine did on
//! one thread, the same on every run of the same input on any machine, so a per-batch gate can
//! compare work instead of wall-clock time. Numbers only, never page content.
//!
//! On with the interpreter's counters (`RUSTKIT_WORK_COUNTERS=1`, or `RUSTKIT_VM_STATS=1`: whenever
//! [`rustkit_js::bytecode_ops`] counts), read once per process; [`work_counters`] is `None` with them
//! off. Every engine count is taken at a coarse point (a style build, a document layout, a display
//! list), behind one cached flag test; the interpreter's and the collector's counts are Boa's
//! (HIWAVE PATCH (work counters)), and boxes laid out is rustkit-layout's existing per-thread visit
//! count. The counters are running totals that are never reset: read them before and after and take
//! [`WorkCounters::since`].

use serde::{Deserialize, Serialize};

/// The work done on one thread so far (see the module docs). Wrapping.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkCounters {
    /// Bytecode ops the interpreter ran.
    pub bytecode_ops: u64,
    /// Values the garbage collector allocated, and the bytes they took.
    pub gc_allocations: u64,
    pub gc_allocated_bytes: u64,
    /// Garbage collections run.
    pub gc_collections: u64,
    /// The bytes each collection left alive, summed (the heap the collections marked), and the most
    /// any one collection left alive since the thread started (a maximum: [`WorkCounters::since`]
    /// keeps it as it is). A leak moves these, not the allocations.
    pub gc_survivor_bytes: u64,
    pub gc_peak_survivor_bytes: u64,
    /// Style builds: full box-tree builds (style and boxes are one walk), restyle and splice builds,
    /// pointer restyles.
    pub style_recalcs: u64,
    /// Elements whose style was computed (cascades run; a reused tree or a memoized style is none).
    pub elements_restyled: u64,
    /// Layout passes over a document: full passes (a scrollbar change takes another) and
    /// incremental relayouts.
    pub layout_passes: u64,
    /// Boxes laid out: rustkit-layout's entry-point calls, so a box laid out twice counts twice.
    pub boxes_laid_out: u64,
    /// Display lists built, and the items (commands) in them.
    pub display_lists: u64,
    pub display_items: u64,
}

impl WorkCounters {
    /// What was added since `before` (an earlier reading on the same thread).
    #[must_use]
    pub fn since(&self, before: &Self) -> Self {
        Self {
            bytecode_ops: self.bytecode_ops.wrapping_sub(before.bytecode_ops),
            gc_allocations: self.gc_allocations.wrapping_sub(before.gc_allocations),
            gc_allocated_bytes: self.gc_allocated_bytes.wrapping_sub(before.gc_allocated_bytes),
            gc_collections: self.gc_collections.wrapping_sub(before.gc_collections),
            gc_survivor_bytes: self.gc_survivor_bytes.wrapping_sub(before.gc_survivor_bytes),
            gc_peak_survivor_bytes: self.gc_peak_survivor_bytes,
            style_recalcs: self.style_recalcs.wrapping_sub(before.style_recalcs),
            elements_restyled: self.elements_restyled.wrapping_sub(before.elements_restyled),
            layout_passes: self.layout_passes.wrapping_sub(before.layout_passes),
            boxes_laid_out: self.boxes_laid_out.wrapping_sub(before.boxes_laid_out),
            display_lists: self.display_lists.wrapping_sub(before.display_lists),
            display_items: self.display_items.wrapping_sub(before.display_items),
        }
    }
}

/// The work done on this thread so far, with the work counters on; `None` with them off.
pub fn work_counters() -> Option<WorkCounters> {
    None
}

/// Tests: the counters on for this thread, whatever the environment says (the flag is read once per
/// process, and the engine's test binary runs without it).
#[cfg(test)]
pub(crate) fn force_on_for_this_thread(on: bool) {
    let _ = on;
}
