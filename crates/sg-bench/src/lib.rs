//! sg-bench: the benchmark driver, the micro-operations and the counters.
//!
//! Counters decide, wall-clock reports: every result is one JSON line.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Garbage-collector work counters for one timed window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GcCounters {
    pub allocations: u64,
    pub allocated_bytes: u64,
    pub collections: u64,
    pub survivor_bytes: u64,
    /// Maximum bytes kept alive by any single collection; preserved across [`Self::since`].
    pub peak_survivor_bytes: u64,
    /// Nursery and old-space collections; for a generational heap their sum is `collections`.
    pub collections_young: u64,
    pub collections_old: u64,
    pub bytes_copied: u64,
    pub bytes_promoted: u64,
    pub bytes_swept: u64,
    pub bytes_traced: u64,
}

impl GcCounters {
    /// Delta from `before` on the same thread (wrapping for cumulative fields).
    #[must_use]
    pub fn since(&self, before: &Self) -> Self {
        Self {
            allocations: self.allocations.wrapping_sub(before.allocations),
            allocated_bytes: self.allocated_bytes.wrapping_sub(before.allocated_bytes),
            collections: self.collections.wrapping_sub(before.collections),
            survivor_bytes: self.survivor_bytes.wrapping_sub(before.survivor_bytes),
            peak_survivor_bytes: self.peak_survivor_bytes,
            collections_young: self.collections_young.wrapping_sub(before.collections_young),
            collections_old: self.collections_old.wrapping_sub(before.collections_old),
            bytes_copied: self.bytes_copied.wrapping_sub(before.bytes_copied),
            bytes_promoted: self.bytes_promoted.wrapping_sub(before.bytes_promoted),
            bytes_swept: self.bytes_swept.wrapping_sub(before.bytes_swept),
            bytes_traced: self.bytes_traced.wrapping_sub(before.bytes_traced),
        }
    }
}

/// Inline-cache hit/miss counters for one timed window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IcCounters {
    pub hits: u64,
    pub misses: u64,
    pub by_site: BTreeMap<String, u64>,
}

impl IcCounters {
    /// Delta from `before` on the same thread.
    #[must_use]
    pub fn since(&self, before: &Self) -> Self {
        let mut by_site = BTreeMap::new();
        for (site, &count) in &self.by_site {
            let prev = before.by_site.get(site).copied().unwrap_or(0);
            let delta = count.wrapping_sub(prev);
            if delta > 0 {
                by_site.insert(site.clone(), delta);
            }
        }
        Self {
            hits: self.hits.wrapping_sub(before.hits),
            misses: self.misses.wrapping_sub(before.misses),
            by_site,
        }
    }
}

/// Deterministic work counters emitted into every benchmark JSONL record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkCounters {
    pub bytecode_ops: u64,
    pub calls: u64,
    pub opcodes: BTreeMap<String, u64>,
    pub ic: IcCounters,
    pub gc: GcCounters,
}

impl WorkCounters {
    /// Delta from `before` on the same thread.
    #[must_use]
    pub fn since(&self, before: &Self) -> Self {
        let mut opcodes = BTreeMap::new();
        for (name, &count) in &self.opcodes {
            let prev = before.opcodes.get(name).copied().unwrap_or(0);
            let delta = count.wrapping_sub(prev);
            if delta > 0 {
                opcodes.insert(name.clone(), delta);
            }
        }
        Self {
            bytecode_ops: self.bytecode_ops.wrapping_sub(before.bytecode_ops),
            calls: self.calls.wrapping_sub(before.calls),
            opcodes,
            ic: self.ic.since(&before.ic),
            gc: self.gc.since(&before.gc),
        }
    }

    /// Compute total IC hits from executed IC site opcodes minus misses.
    #[must_use]
    pub fn compute_ic_hits(&self) -> u64 {
        let total_site_ops: u64 = self
            .ic
            .by_site
            .keys()
            .map(|site| self.opcodes.get(site).copied().unwrap_or(0))
            .sum();
        total_site_ops.saturating_sub(self.ic.misses)
    }

    /// Serialize this counter snapshot as a compact JSON object.
    #[must_use]
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        let _ = write!(
            out,
            "{{\"bytecode_ops\":{},\"calls\":{},\"opcodes\":{},\"ic_hits\":{},\"ic_misses\":{},\"ic_by_site\":{},\"gc_allocations\":{},\"gc_allocated_bytes\":{},\"gc_collections\":{},\"gc_survivor_bytes\":{},\"gc_peak_survivor_bytes\":{}",
            self.bytecode_ops,
            self.calls,
            map_to_json(&self.opcodes),
            self.ic.hits,
            self.ic.misses,
            map_to_json(&self.ic.by_site),
            self.gc.allocations,
            self.gc.allocated_bytes,
            self.gc.collections,
            self.gc.survivor_bytes,
            self.gc.peak_survivor_bytes,
        );
        let _ = write!(
            out,
            ",\"gc_collections_young\":{},\"gc_collections_old\":{},\"gc_bytes_copied\":{},\"gc_bytes_promoted\":{},\"gc_bytes_swept\":{},\"gc_bytes_traced\":{}}}",
            self.gc.collections_young,
            self.gc.collections_old,
            self.gc.bytes_copied,
            self.gc.bytes_promoted,
            self.gc.bytes_swept,
            self.gc.bytes_traced,
        );
        out
    }
}

/// The `schema` of a [`BenchRecord`]. 2 added the `gc_*` fields from `gc_collections_young` on; none changed.
pub const SCHEMA: u32 = 2;

/// One JSONL benchmark result record emitted by an engine harness.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchRecord {
    pub schema: u32,
    pub workload: String,
    pub engine: String,
    pub iteration_ms: Vec<f64>,
    pub gc_final_live_bytes: Option<u64>,
    pub work_counters: Option<WorkCounters>,
    pub load_work_counters: Option<WorkCounters>,
}

impl BenchRecord {
    /// Median of iterations 2..N (or the single iteration when only one ran).
    #[must_use]
    pub fn steady_ms(&self) -> Option<f64> {
        if self.iteration_ms.is_empty() {
            return None;
        }
        let mut slice: Vec<f64> = if self.iteration_ms.len() > 1 {
            self.iteration_ms[1..].to_vec()
        } else {
            self.iteration_ms.clone()
        };
        slice.sort_by(f64::total_cmp);
        let mid = slice.len() / 2;
        if slice.len() % 2 == 1 {
            Some(slice[mid])
        } else {
            Some((slice[mid - 1] + slice[mid]) / 2.0)
        }
    }

    /// Serialize this record as one JSON line (without trailing newline).
    #[must_use]
    pub fn to_json_line(&self) -> String {
        let mut out = String::new();
        let _ = write!(
            out,
            "{{\"schema\":{},\"workload\":{},\"engine\":{},\"iterations\":{},\"iteration_ms\":[",
            self.schema,
            quote_json(&self.workload),
            quote_json(&self.engine),
            self.iteration_ms.len(),
        );
        for (i, ms) in self.iteration_ms.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(out, "{ms:.3}");
        }
        out.push(']');
        if let Some(steady) = self.steady_ms() {
            let _ = write!(out, ",\"steady_ms\":{steady:.3}");
        }
        if let Some(live) = self.gc_final_live_bytes {
            let _ = write!(out, ",\"gc_final_live_bytes\":{live}");
        }
        if let Some(wc) = &self.work_counters {
            let _ = write!(out, ",\"work_counters\":{}", wc.to_json());
        }
        if let Some(lwc) = &self.load_work_counters {
            let _ = write!(out, ",\"load_work_counters\":{}", lwc.to_json());
        }
        out.push('}');
        out
    }
}

fn map_to_json(map: &BTreeMap<String, u64>) -> String {
    let mut out = String::from("{");
    for (i, (k, v)) in map.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(out, "{}:{v}", quote_json(k));
    }
    out.push('}');
    out
}

fn quote_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_counters_since_computes_deltas_and_preserves_peak_survivor() {
        let mut before = WorkCounters {
            bytecode_ops: 100,
            calls: 10,
            opcodes: BTreeMap::from([("Add".into(), 40), ("Nop".into(), 5)]),
            ic: IcCounters {
                hits: 15,
                misses: 2,
                by_site: BTreeMap::from([("GetPropertyByName".into(), 2)]),
            },
            gc: GcCounters {
                allocations: 10,
                allocated_bytes: 1000,
                collections: 1,
                survivor_bytes: 400,
                peak_survivor_bytes: 400,
                collections_young: 1,
                bytes_copied: 400,
                ..GcCounters::default()
            },
        };
        let after = WorkCounters {
            bytecode_ops: 250,
            calls: 24,
            opcodes: BTreeMap::from([("Add".into(), 90), ("Nop".into(), 5), ("Call".into(), 14)]),
            ic: IcCounters {
                hits: 32,
                misses: 5,
                by_site: BTreeMap::from([("GetPropertyByName".into(), 5)]),
            },
            gc: GcCounters {
                allocations: 15,
                allocated_bytes: 1512,
                collections: 2,
                survivor_bytes: 656,
                peak_survivor_bytes: 512,
                collections_young: 1,
                collections_old: 1,
                bytes_copied: 500,
                bytes_promoted: 156,
                bytes_swept: 64,
                bytes_traced: 128,
            },
        };
        let delta = after.since(&before);
        assert_eq!(delta.bytecode_ops, 150);
        assert_eq!(delta.calls, 14);
        assert_eq!(delta.opcodes.get("Add"), Some(&50));
        assert_eq!(delta.opcodes.get("Call"), Some(&14));
        assert!(!delta.opcodes.contains_key("Nop"));
        assert_eq!(delta.ic.hits, 17);
        assert_eq!(delta.ic.misses, 3);
        assert_eq!(delta.ic.by_site.get("GetPropertyByName"), Some(&3));
        assert_eq!(delta.gc.allocations, 5);
        assert_eq!(delta.gc.allocated_bytes, 512);
        assert_eq!(delta.gc.collections, 1);
        assert_eq!(delta.gc.survivor_bytes, 256);
        assert_eq!(delta.gc.peak_survivor_bytes, 512);
        assert_eq!((delta.gc.collections_young, delta.gc.collections_old), (0, 1));
        assert_eq!((delta.gc.bytes_copied, delta.gc.bytes_promoted), (100, 156));
        assert_eq!((delta.gc.bytes_swept, delta.gc.bytes_traced), (64, 128));
        before.opcodes.clear();
    }

    #[test]
    fn compute_ic_hits_subtracts_misses_from_site_opcodes() {
        let counters = WorkCounters {
            bytecode_ops: 100,
            calls: 2,
            opcodes: BTreeMap::from([
                ("GetPropertyByName".into(), 20),
                ("SetPropertyByName".into(), 10),
            ]),
            ic: IcCounters {
                hits: 0,
                misses: 4,
                by_site: BTreeMap::from([
                    ("GetPropertyByName".into(), 3),
                    ("SetPropertyByName".into(), 1),
                ]),
            },
            gc: GcCounters::default(),
        };
        assert_eq!(counters.compute_ic_hits(), 26);
    }

    #[test]
    fn bench_record_serializes_required_counter_fields_to_json_line() {
        let wc = WorkCounters {
            bytecode_ops: 120,
            calls: 14,
            opcodes: BTreeMap::from([("Add".into(), 40), ("GetPropertyByName".into(), 20)]),
            ic: IcCounters {
                hits: 17,
                misses: 3,
                by_site: BTreeMap::from([("GetPropertyByName".into(), 3)]),
            },
            gc: GcCounters {
                allocations: 5,
                allocated_bytes: 512,
                collections: 1,
                survivor_bytes: 256,
                peak_survivor_bytes: 256,
                collections_young: 2,
                collections_old: 3,
                bytes_copied: 4,
                bytes_promoted: 5,
                bytes_swept: 6,
                bytes_traced: 7,
            },
        };
        let record = BenchRecord {
            schema: SCHEMA,
            workload: "prop_read_hit".into(),
            engine: "boa".into(),
            iteration_ms: vec![12.0, 4.0, 6.0, 5.0],
            gc_final_live_bytes: Some(4096),
            work_counters: Some(wc),
            load_work_counters: None,
        };
        let json = record.to_json_line();
        assert!(json.contains("\"schema\":2"));
        assert!(json.contains(concat!(
            "\"gc_peak_survivor_bytes\":256,\"gc_collections_young\":2,\"gc_collections_old\":3,",
            "\"gc_bytes_copied\":4,\"gc_bytes_promoted\":5,\"gc_bytes_swept\":6,\"gc_bytes_traced\":7}"
        )));
        assert!(json.contains("\"steady_ms\":5.000"));
        assert!(json.contains("\"calls\":14"));
        assert!(json.contains("\"opcodes\":{\"Add\":40,\"GetPropertyByName\":20}"));
        assert!(json.contains("\"ic_hits\":17"));
        assert!(json.contains("\"ic_misses\":3"));
        assert!(json.contains("\"ic_by_site\":{\"GetPropertyByName\":3}"));
        assert!(json.contains("\"gc_final_live_bytes\":4096"));
    }
}
