//! The allocation-mutator harness (design section 9): three programs written against the handle API, checked
//! against the standard library's collections, with the heap's counters printed as `sg-bench` JSON.
//! Run with `cargo test -p sg-heap --test mutators -- --nocapture` to see the lines.

mod common;

use common::{int, NONE, W};
use sg_bench::{BenchRecord, GcCounters, WorkCounters, SCHEMA};
use sg_heap::{Config, Counters, Heap, Local, Scope};
use std::collections::{BTreeMap, VecDeque};

fn as_int(value: W) -> u32 {
    value.as_int32().unwrap_or_else(|| panic!("{value:?} is not an integer")) as u32
}

/// Smaller under Miri, which is a few hundred times slower.
const STEPS: u32 = if cfg!(miri) { 60 } else { 20_000 };

/// Runs `program` on its own heap, prints its counters and returns them.
fn measure(name: &str, config: Config, program: fn(&Scope<W>)) -> Counters {
    let heap = Heap::new(config);
    program(&heap.scope());
    heap.scavenge();
    let counters = heap.counters();
    let Counters {
        allocations,
        allocated_bytes,
        collections_young,
        collections_old,
        bytes_copied,
        bytes_promoted,
        bytes_traced,
        bytes_swept,
        peak_survivor_bytes,
    } = counters;
    let gc = GcCounters {
        allocations,
        allocated_bytes,
        collections: collections_young + collections_old,
        survivor_bytes: bytes_copied + bytes_promoted + bytes_traced,
        peak_survivor_bytes,
        collections_young,
        collections_old,
        bytes_copied,
        bytes_promoted,
        bytes_traced,
        bytes_swept,
        ..GcCounters::default()
    };
    let record = BenchRecord {
        schema: SCHEMA,
        workload: name.into(),
        engine: "sg-heap".into(),
        iteration_ms: Vec::new(),
        gc_final_live_bytes: None,
        work_counters: Some(WorkCounters { gc, ..WorkCounters::default() }),
        load_work_counters: None,
    };
    println!("{}", record.to_json_line());
    counters
}

/// Right answers with a small nursery, and with a collection at every allocation; the same counters twice.
fn check(name: &str, program: fn(&Scope<W>)) -> Counters {
    let config = Config { nursery_bytes: if cfg!(miri) { 1 << 10 } else { 16 << 10 }, ..Config::default() };
    let config = Config { first_old_collection_bytes: 2 * config.nursery_bytes, ..config };
    let counters = measure(name, config, program);
    assert_eq!(measure(name, config, program), counters, "the counters repeat");
    let stressed = measure(name, Config { stress: 1, ..config }, program);
    assert_eq!(stressed.allocations, counters.allocations);
    assert!(stressed.collections_young > stressed.allocations);
    assert!(stressed.bytes_promoted > 0);
    assert_eq!(stressed.collections_old, stressed.allocations);
    counters
}

/// The same operations for every run.
struct Random(u32);

impl Random {
    fn below(&mut self, n: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 % n
    }
}

const WINDOW: u32 = 32;
const LITERAL_SLOTS: u32 = 4;

/// Allocates literals and keeps the last `WINDOW` alive.
fn literal_churn(scope: &Scope<W>) {
    let window = scope.alloc(0, WINDOW).unwrap();
    let mut model = VecDeque::new();
    for step in 0..STEPS {
        let inner = scope.child();
        let literal = inner.alloc(1, LITERAL_SLOTS).unwrap();
        for slot in 0..LITERAL_SLOTS {
            inner.store_immediate(literal, slot, int(step + slot));
        }
        inner.store(window, step % WINDOW, literal);
        model.push_back(step);
        if model.len() > WINDOW as usize {
            model.pop_front();
        }
    }
    for step in model {
        let inner = scope.child();
        let literal = inner.load(window, step % WINDOW);
        for slot in 0..LITERAL_SLOTS {
            assert_eq!(inner.peek(literal, slot), int(step + slot));
        }
    }
}

#[test]
fn literal_churn_allocates_what_the_layout_says() {
    let counters = check("literal-churn", literal_churn);
    let literal_bytes = 8 * (2 + u64::from(LITERAL_SLOTS));
    let window_bytes = 8 * (2 + u64::from(WINDOW));
    assert_eq!(counters.allocations, u64::from(STEPS) + 1);
    assert_eq!(counters.allocated_bytes, u64::from(STEPS) * literal_bytes + window_bytes);
    assert!(counters.peak_survivor_bytes <= u64::from(WINDOW) * literal_bytes + window_bytes);
}

/// Splay-tree node slots.
const KEY: u32 = 0;
const LEFT: u32 = 1;
const RIGHT: u32 = 2;

fn node(scope: &Scope<W>, at: Local, key: u32) {
    let inner = scope.child();
    let new = inner.alloc(2, 3).unwrap();
    inner.store_immediate(new, KEY, int(key));
    inner.assign(at, new);
}

/// Copies `from[from_slot]` into `to[to_slot]`.
fn copy(scope: &Scope<W>, to: Local, to_slot: u32, from: Local, from_slot: u32) {
    let inner = scope.child();
    let value = inner.load(from, from_slot);
    inner.store(to, to_slot, value);
}

/// Top-down splay: moves `key`, or a neighbour of where it would be, to the root.
fn splay(scope: &Scope<W>, root: Local, key: u32) {
    if scope.get(root) == NONE {
        return;
    }
    let s = scope.child();
    let sides = s.alloc(2, 3).unwrap();
    let (left, right, next) = (s.immediate(NONE), s.immediate(NONE), s.immediate(NONE));
    s.assign(left, sides);
    s.assign(right, sides);
    loop {
        let at = as_int(s.peek(root, KEY));
        if key == at {
            break;
        }
        // Going left hangs the root on the right-hand tree, and the other way round.
        let (near, far, hang) = if key < at { (LEFT, RIGHT, right) } else { (RIGHT, LEFT, left) };
        if s.peek(root, near) == NONE {
            break;
        }
        s.load_into(next, root, near);
        let next_key = as_int(s.peek(next, KEY));
        if key != next_key && (key < at) == (key < next_key) {
            copy(&s, root, near, next, far);
            s.store(next, far, root);
            s.assign(root, next);
            if s.peek(root, near) == NONE {
                break;
            }
        }
        s.store(hang, near, root);
        s.assign(hang, root);
        s.load_into(next, root, near);
        s.assign(root, next);
    }
    copy(&s, left, RIGHT, root, LEFT);
    copy(&s, right, LEFT, root, RIGHT);
    copy(&s, root, LEFT, sides, RIGHT);
    copy(&s, root, RIGHT, sides, LEFT);
}

/// Inserts, looks up and removes random keys, then walks the tree in order.
fn splay_tree(scope: &Scope<W>) {
    let root = scope.immediate(NONE);
    let mut model = BTreeMap::new();
    let mut random = Random(1);
    for _ in 0..STEPS {
        let key = random.below(500);
        let s = scope.child();
        splay(&s, root, key);
        let found = s.get(root) != NONE && s.peek(root, KEY) == int(key);
        assert_eq!(found, model.contains_key(&key), "key {key}");
        if !found {
            let new = s.immediate(NONE);
            node(&s, new, key);
            if s.get(root) != NONE {
                let (low, high) = if key < as_int(s.peek(root, KEY)) { (LEFT, RIGHT) } else { (RIGHT, LEFT) };
                copy(&s, new, low, root, low);
                s.store_immediate(root, low, NONE);
                s.store(new, high, root);
            }
            s.assign(root, new);
            model.insert(key, ());
        } else if random.below(2) == 0 {
            let right = s.load(root, RIGHT);
            if s.peek(root, LEFT) == NONE {
                s.assign(root, right);
            } else {
                let left = s.load(root, LEFT);
                s.assign(root, left);
                splay(&s, root, key);
                s.store(root, RIGHT, right);
            }
            model.remove(&key);
        }
    }
    let mut keys = Vec::new();
    walk(scope, root, &mut keys);
    assert_eq!(keys, model.into_keys().collect::<Vec<_>>());
}

fn walk(scope: &Scope<W>, at: Local, keys: &mut Vec<u32>) {
    if scope.get(at) == NONE {
        return;
    }
    let s = scope.child();
    walk(&s, s.load(at, LEFT), keys);
    keys.push(as_int(s.peek(at, KEY)));
    walk(&s, s.load(at, RIGHT), keys);
}

#[test]
fn splay_tree_agrees_with_a_btreemap() {
    check("splay-tree", splay_tree);
}

/// Hash-map entry slots after `KEY`.
const VALUE: u32 = 1;
const NEXT: u32 = 2;

/// Leaves the entry for `key` (or nothing) in `entry`, and the one before it in the chain in `before`.
fn find(scope: &Scope<W>, buckets: Local, key: u32, entry: Local, before: Local) {
    let s = scope.child();
    let none = s.immediate(NONE);
    s.assign(before, none);
    s.load_into(entry, buckets, key % s.slots(buckets));
    while s.get(entry) != NONE && s.peek(entry, KEY) != int(key) {
        s.assign(before, entry);
        s.load_into(entry, before, NEXT);
    }
}

/// Puts `entry` first in the chain for `key`.
fn link(scope: &Scope<W>, buckets: Local, key: u32, entry: Local) {
    let bucket = key % scope.slots(buckets);
    copy(scope, entry, NEXT, buckets, bucket);
    scope.store(buckets, bucket, entry);
}

/// A chained hash map that doubles when full; inserts, overwrites and deletes random keys.
fn hash_map(scope: &Scope<W>) {
    let buckets = scope.immediate(NONE);
    {
        let s = scope.child();
        s.assign(buckets, s.alloc(3, 8).unwrap());
    }
    let mut model = BTreeMap::new();
    let mut random = Random(2);
    for step in 0..STEPS {
        let key = random.below(3000);
        let s = scope.child();
        let (entry, before) = (s.immediate(NONE), s.immediate(NONE));
        find(&s, buckets, key, entry, before);
        let found = s.get(entry) != NONE;
        assert_eq!(found.then(|| s.peek(entry, VALUE)), model.get(&key).map(|&v| int(v)), "key {key}");
        if found && random.below(3) == 0 {
            if s.get(before) == NONE {
                copy(&s, buckets, key % s.slots(buckets), entry, NEXT);
            } else {
                copy(&s, before, NEXT, entry, NEXT);
            }
            model.remove(&key);
            continue;
        }
        if !found {
            if model.len() as u32 == s.slots(buckets) {
                grow(&s, buckets);
            }
            node(&s, entry, key);
            link(&s, buckets, key, entry);
        }
        s.store_immediate(entry, VALUE, int(step));
        model.insert(key, step);
    }
    let s = scope.child();
    let (entry, before) = (s.immediate(NONE), s.immediate(NONE));
    for key in 0..3000 {
        find(&s, buckets, key, entry, before);
        let value = (s.get(entry) != NONE).then(|| s.peek(entry, VALUE));
        assert_eq!(value, model.get(&key).map(|&v| int(v)), "key {key}");
    }
}

fn grow(scope: &Scope<W>, buckets: Local) {
    let s = scope.child();
    let bigger = s.alloc(3, s.slots(buckets) * 2).unwrap();
    let (entry, next) = (s.immediate(NONE), s.immediate(NONE));
    for bucket in 0..s.slots(buckets) {
        s.load_into(entry, buckets, bucket);
        while s.get(entry) != NONE {
            s.load_into(next, entry, NEXT);
            link(&s, bigger, as_int(s.peek(entry, KEY)), entry);
            s.assign(entry, next);
        }
    }
    s.assign(buckets, bigger);
}

#[test]
fn hash_map_agrees_with_a_btreemap() {
    check("hash-map", hash_map);
}
