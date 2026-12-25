//! Any 64 bits may be passed to the access-by-value methods. These feed them random words, words next to real
//! objects and words that used to be objects, while the heap allocates and collects, in normal and in stress mode.
//! Miri checks that nothing reads or writes outside a live block or unaligned:
//! `cargo +nightly miri test -p sg-heap --test raw_words`.

mod common;

use common::{int, NONE, W};
use sg_heap::{Config, Heap, Local, RootSource, Scope, Word, STRING};
use std::cell::Cell;
use std::collections::HashMap;
use std::process::Command;
use std::rc::Rc;

struct Registers(Vec<Cell<W>>);

impl RootSource<W> for Registers {
    fn visit(&self, visit: &mut dyn FnMut(W) -> W) {
        self.0.iter().for_each(|cell| cell.set(visit(cell.get())));
    }
}

/// xorshift64: the same words every run.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// A word that is, or nearly is, or was, a pointer to an object.
fn hostile(random: &mut Random, seen: &[W]) -> W {
    let near = seen[random.below(seen.len())];
    match random.below(6) {
        0 => W::from_bits(random.next()),
        // Another tag on a real address.
        1 => W::from_bits((near.bits() & ((1 << 48) - 1)) | (random.next() & !((1 << 48) - 1))),
        // Inside, before or past an object, aligned or not.
        2 => W::from_bits(near.bits().wrapping_add(random.below(64) as u64).wrapping_sub(32)),
        3 => W::from_bits(near.bits() ^ (1 << random.below(64))),
        // As it was: live, moved or freed.
        _ => near,
    }
}

/// What an accepted object must be like, by kind: kind 1 has 3 values, kind 2 none, the data kind 4 words, and
/// the large one more than a page holds in one object.
const SHAPES: [(u16, u32, bool); 4] = [(1, 3, false), (2, 0, false), (STRING, 4, true), (3, 9_000, false)];

fn run(config: Config, rounds: usize, seed: u64) {
    let heap: Heap<W> = Heap::new(config);
    let registers = Rc::new(Registers((0..8).map(|_| Cell::new(NONE)).collect()));
    heap.set_root_source(registers.clone());
    let mut random = Random(seed);
    let mut seen = vec![int(0)];
    let sizes: HashMap<u16, (u32, bool)> = SHAPES.iter().map(|&(kind, slots, data)| (kind, (slots, data))).collect();
    // Without these a change that refused everything would pass.
    let (mut accepted, mut pointers_stored) = (0, 0);
    for _ in 0..rounds {
        match random.below(10) {
            0..=2 => {
                let (kind, slots, data) = SHAPES[if random.below(20) == 0 { 3 } else { random.below(3) }];
                let scope = heap.scope();
                let local = if data { scope.alloc_data(kind, slots) } else { scope.alloc(kind, slots) }.unwrap();
                let value = scope.get(local);
                registers.0[random.below(8)].set(value);
                seen.push(value);
            }
            3 => registers.0[random.below(8)].set(NONE),
            4 if random.below(4) == 0 => heap.collect(),
            4 => heap.scavenge(),
            _ => {}
        }
        // Registers move; what they held before stays in `seen` as stale words.
        seen.push(registers.0[random.below(8)].get());
        if seen.len() > 64 {
            seen.swap_remove(random.below(seen.len()));
        }
        // Half of the words are what a register holds now, so that the accepted paths run too.
        let mut draw = || match random.below(2) {
            0 => registers.0[random.below(8)].get(),
            _ => hostile(&mut random, &seen),
        };
        let (object, value) = (draw(), draw());
        let index = [0, 1, 2, 3, 4, 8_999, 9_000, u32::MAX][random.below(8)];
        let Some(kind) = heap.kind_of(object) else {
            assert_eq!((heap.slots_of(object), heap.shape_of(object)), (None, None), "{object:?}");
            assert_eq!((heap.read_slot(object, index), heap.read_data(object, index)), (None, None));
            assert!(!heap.write_slot(object, index, int(1)) && !heap.write_data(object, index, 1));
            assert!(!heap.set_shape_of(object, 1));
            continue;
        };
        accepted += 1;
        let (slots, data) = sizes[&kind];
        assert_eq!(heap.slots_of(object), Some(slots), "{object:?}");
        assert_eq!(heap.read_slot(object, index).is_some(), !data && index < slots);
        assert_eq!(heap.read_data(object, index).is_some(), data && index < slots);
        let stored = !data && index < slots && (value.addr().is_none() || heap.kind_of(value).is_some());
        assert_eq!(heap.write_slot(object, index, value), stored, "{value:?}");
        assert_eq!(heap.write_data(object, index, value.bits()), data && index < slots);
        assert!(heap.set_shape_of(object, value.bits()));
        pointers_stored += usize::from(stored && value.addr().is_some());
        if let Some(read) = heap.read_slot(object, index) {
            // A value read from an accepted object is an immediate or an object again.
            assert!(read.addr().is_none() || heap.kind_of(read).is_some(), "{read:?}");
        }
    }
    heap.collect();
    assert!(accepted > rounds / 20 && pointers_stored > rounds / 200, "{accepted} {pointers_stored} of {rounds}");
}

/// Miri runs the same code far more slowly.
const ROUNDS: usize = if cfg!(miri) { 400 } else { 200_000 };

#[test]
fn hostile_words_with_collections_only_when_due() {
    run(Config { nursery_bytes: 512, first_old_collection_bytes: 4096, ..Config::default() }, ROUNDS, 1);
}

#[test]
fn hostile_words_with_a_collection_before_every_allocation() {
    run(Config { nursery_bytes: 512, stress: 1, ..Config::default() }, ROUNDS / 4, 2);
}

/// A root source that keeps one register properly until the visit it is armed for, and then does what it was named
/// to do. A collection visits twice: visit 1 is the scavenge's, visit 2 the mark's. Run in a child process.
struct Intruder {
    heap: &'static Heap<W>,
    scope: &'static Scope<'static, W>,
    holder: Local<'static>,
    young: Local<'static>,
    register: Cell<W>,
    does: String,
    at: u32,
    visits: Cell<u32>,
}

impl RootSource<W> for Intruder {
    fn visit(&self, visit: &mut dyn FnMut(W) -> W) {
        self.visits.set(self.visits.get() + 1);
        if self.visits.get() != self.at {
            self.register.set(visit(self.register.get()));
            return;
        }
        match self.does.as_str() {
            "allocate" => drop(self.scope.alloc(1, 1)),
            "collect" => self.heap.collect(),
            "read" => drop(self.heap.kind_of(W::pointer(0, 0x1000))),
            "get" => drop(self.scope.get(self.holder)),
            "load" => drop(self.scope.load(self.holder, 0)),
            // The holder is old and the object stored into it young: the write the barrier has to see.
            "store" => self.scope.store(self.holder, 0, self.young),
            "immediate" => drop(self.scope.immediate(int(1))),
            "stray" => drop(visit(W::pointer(0, 0x1000))),
            // A real object under the tag of another sort.
            "tag" => drop(visit(W::pointer(STRING, self.register.get().addr().unwrap()))),
            other => panic!("no such case: {other}"),
        }
    }
}

fn intrude(does: &str, at: u32) {
    let config = Config { nursery_bytes: 512, stress: u32::MAX, ..Config::default() };
    let heap: &'static Heap<W> = Box::leak(Box::new(Heap::new(config)));
    let scope: &'static Scope<'static, W> = Box::leak(Box::new(heap.scope()));
    let holder = scope.alloc(1, 1).unwrap();
    heap.scavenge();
    heap.scavenge();
    let young = scope.alloc(2, 1).unwrap();
    let register = Cell::new(scope.get(scope.alloc(1, 1).unwrap()));
    let does = does.to_string();
    let visits = Cell::new(0);
    heap.set_root_source(Rc::new(Intruder { heap, scope, holder, young, register, does, at, visits }));
    heap.collect();
}

const CHILD: &str = "SG_HEAP_TEST_INTRUDER";

#[test]
#[cfg_attr(miri, ignore = "starts processes")]
fn a_root_source_that_reaches_into_the_heap_is_stopped() {
    if let Ok(case) = std::env::var(CHILD) {
        let (does, at) = case.split_once(' ').unwrap();
        intrude(does, at.parse().unwrap());
        return;
    }
    let cases = [
        ("allocate", "allocation during a collection"),
        ("collect", "a collection during a collection"),
        ("read", "the heap read during a collection"),
        // The handle stack is borrowed for the whole visit, and every handle method goes to it.
        ("get", "borrowed"),
        ("load", "borrowed"),
        ("store", "borrowed"),
        ("immediate", "borrowed"),
        ("stray", "an outside root points at no object"),
        ("tag", "an outside root has the wrong tag"),
    ];
    let mut wrong = Vec::new();
    for (does, message) in cases {
        for at in [1, 2] {
            let name = "a_root_source_that_reaches_into_the_heap_is_stopped";
            let child = Command::new(std::env::current_exe().unwrap())
                .args([name, "--exact", "--nocapture"])
                .env(CHILD, format!("{does} {at}"))
                .output()
                .unwrap();
            let errors = String::from_utf8_lossy(&child.stderr);
            if child.status.success() || !errors.contains(message) {
                wrong.push(format!("{does} at visit {at}"));
            }
        }
    }
    assert!(wrong.is_empty(), "not stopped: {wrong:?}");
}
