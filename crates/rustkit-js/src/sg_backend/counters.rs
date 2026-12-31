//! Thread-local work and opcode counters for the SG backend (`P1-7`).

use crate::types::GcWork;
use sg_bytecode::Op;
use std::cell::RefCell;
use std::sync::OnceLock;

static WORK_COUNTERS_ON: OnceLock<bool> = OnceLock::new();
static VM_STATS_ON: OnceLock<bool> = OnceLock::new();

pub(crate) fn vm_stats_enabled() -> bool {
    *VM_STATS_ON.get_or_init(|| std::env::var_os("RUSTKIT_VM_STATS").is_some_and(|v| v == "1"))
}

/// Whether the work counters are on. They count opcodes, so with them every script runs in the interpreter
/// (`Vm::set_counting`): their figures are the work of a script, and times taken beside them are not the app's.
pub(crate) fn work_counters_enabled() -> bool {
    *WORK_COUNTERS_ON.get_or_init(|| {
        vm_stats_enabled() || std::env::var_os("RUSTKIT_WORK_COUNTERS").is_some_and(|v| v == "1")
    })
}

struct ThreadCounters {
    units: u64,
    ops_total: u64,
    ops: Vec<u64>,
    gc: GcWork,
}

impl Default for ThreadCounters {
    fn default() -> Self {
        Self { units: 0, ops_total: 0, ops: vec![0; Op::NAMES.len()], gc: GcWork::default() }
    }
}

thread_local! {
    static COUNTERS: RefCell<ThreadCounters> = RefCell::new(ThreadCounters::default());
}

pub(crate) fn record_gc_delta(
    allocs: u64,
    bytes: u64,
    collections: u64,
    survivor_bytes: u64,
    peak_survivor_bytes: u64,
) {
    COUNTERS.with(|c| {
        let mut c = c.borrow_mut();
        c.gc.allocations = c.gc.allocations.wrapping_add(allocs);
        c.gc.allocated_bytes = c.gc.allocated_bytes.wrapping_add(bytes);
        c.gc.collections = c.gc.collections.wrapping_add(collections);
        c.gc.survivor_bytes = c.gc.survivor_bytes.wrapping_add(survivor_bytes);
        if peak_survivor_bytes > c.gc.peak_survivor_bytes {
            c.gc.peak_survivor_bytes = peak_survivor_bytes;
        }
    });
}

pub(crate) fn gc_work() -> Option<GcWork> {
    if !work_counters_enabled() {
        return None;
    }
    Some(COUNTERS.with(|c| c.borrow().gc))
}

pub(crate) fn record_delta(units_delta: u64, ops_deltas: &[u64]) {
    COUNTERS.with(|c| {
        let mut c = c.borrow_mut();
        c.units = c.units.wrapping_add(units_delta);
        if !ops_deltas.is_empty() {
            let mut sum = 0u64;
            for (slot, &d) in c.ops.iter_mut().zip(ops_deltas.iter()) {
                *slot = slot.wrapping_add(d);
                sum = sum.wrapping_add(d);
            }
            c.ops_total = c.ops_total.wrapping_add(sum);
        }
    });
}

pub(crate) fn work_units() -> u64 {
    COUNTERS.with(|c| c.borrow().units)
}

pub(crate) fn bytecode_ops() -> Option<u64> {
    if !work_counters_enabled() {
        return None;
    }
    Some(COUNTERS.with(|c| c.borrow().ops_total))
}

pub(crate) fn vm_stats_opcode_count(name: &str) -> Option<u64> {
    if !vm_stats_enabled() {
        return None;
    }
    let idx = Op::NAMES.iter().position(|&n| n == name)?;
    Some(COUNTERS.with(|c| c.borrow().ops.get(idx).copied().unwrap_or(0)))
}

pub(crate) fn vm_stats_opcodes() -> Option<Vec<(&'static str, u64)>> {
    if !work_counters_enabled() {
        return None;
    }
    Some(COUNTERS.with(|c| {
        let c = c.borrow();
        Op::NAMES
            .iter()
            .copied()
            .zip(c.ops.iter().copied())
            .filter(|(_, n)| *n > 0)
            .collect()
    }))
}

pub(crate) fn vm_stats_report() -> String {
    if !vm_stats_enabled() {
        return String::new();
    }
    let total = COUNTERS.with(|c| c.borrow().ops_total);
    let mut rows = vm_stats_opcodes().unwrap_or_default();
    rows.sort_by(|a, b| b.1.cmp(&a.1));
    let mut out = format!("vm stats: {total} opcodes\n");
    for (name, count) in rows {
        out.push_str(&format!("  {name}: {count}\n"));
    }
    out
}

pub(crate) fn sync_vm(
    vm: &sg_vm::Vm<sg_store::HeapStore>,
    prev_units: &std::cell::Cell<u64>,
    prev_ops: &std::cell::RefCell<Vec<u64>>,
    prev_gc: &std::cell::Cell<(u64, u64, u64, u64)>,
) {
    if work_counters_enabled() {
        let gc = vm.scope().store().counters();
        let colls = gc.collections_young.wrapping_add(gc.collections_old);
        let (pa, pb, pc, ps) = prev_gc.replace((gc.allocations, gc.allocated_bytes, colls, gc.bytes_traced));
        record_gc_delta(
            gc.allocations.wrapping_sub(pa),
            gc.allocated_bytes.wrapping_sub(pb),
            colls.wrapping_sub(pc),
            gc.bytes_traced.wrapping_sub(ps),
            gc.peak_survivor_bytes,
        );
    }
    let counts = vm.counts();
    let prev_u = prev_units.replace(counts.units);
    let u_delta = counts.units.wrapping_sub(prev_u);
    if counts.ops.is_empty() {
        if u_delta != 0 {
            record_delta(u_delta, &[]);
        }
        return;
    }
    let mut prev = prev_ops.borrow_mut();
    if prev.len() < counts.ops.len() {
        prev.resize(counts.ops.len(), 0);
    }
    let mut deltas = vec![0u64; counts.ops.len()];
    for (i, &cur) in counts.ops.iter().enumerate() {
        deltas[i] = cur.wrapping_sub(prev[i]);
        prev[i] = cur;
    }
    record_delta(u_delta, &deltas);
}
