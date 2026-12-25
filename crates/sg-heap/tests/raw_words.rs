//! Any 64 bits may be passed to the access-by-value methods. These feed them random words, words next to real
//! objects and words that used to be objects, while the heap allocates and collects, in normal and in stress mode.
//! Miri checks that nothing reads or writes outside a live block or unaligned:
//! `cargo +nightly miri test -p sg-heap --test raw_words`.

mod common;

use common::{int, NONE, W};
use sg_heap::{Config, Heap, RootSource, Word, STRING};
use std::cell::{Cell, RefCell};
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

/// What a root source does from inside `visit`, chosen by name, in a child process: the end of each is an abort.
struct Intruder {
    heap: Rc<Heap<W>>,
    does: String,
    stray: RefCell<Option<W>>,
}

impl RootSource<W> for Intruder {
    fn visit(&self, _: &mut dyn FnMut(W) -> W) {
        match self.does.as_str() {
            "allocate" => drop(self.heap.scope().alloc(1, 1).map(|_| ())),
            "collect" => self.heap.collect(),
            "read" => drop(self.heap.kind_of(self.stray.borrow().unwrap())),
            _ => {}
        }
    }
}

struct Stray;

impl RootSource<W> for Stray {
    fn visit(&self, visit: &mut dyn FnMut(W) -> W) {
        visit(W::pointer(0, 0x1000));
    }
}

const CHILD: &str = "SG_HEAP_TEST_INTRUDER";

#[test]
#[cfg_attr(miri, ignore = "starts processes")]
fn a_root_source_that_reaches_into_the_heap_ends_the_process() {
    if let Ok(does) = std::env::var(CHILD) {
        let heap: Rc<Heap<W>> = Rc::new(Heap::new(Config::default()));
        if does == "stray" {
            heap.set_root_source(Rc::new(Stray));
        } else {
            let stray = RefCell::new(Some(W::pointer(0, 0x1000)));
            heap.set_root_source(Rc::new(Intruder { heap: heap.clone(), does, stray }));
        }
        heap.collect();
        return;
    }
    let cases = [
        ("allocate", "allocation during a collection"),
        ("collect", "a collection during a collection"),
        ("read", "the heap read during a collection"),
        ("stray", "an outside root points at no object"),
    ];
    for (does, message) in cases {
        let name = "a_root_source_that_reaches_into_the_heap_ends_the_process";
        let child = Command::new(std::env::current_exe().unwrap())
            .args([name, "--exact", "--nocapture"])
            .env(CHILD, does)
            .output()
            .unwrap();
        let errors = String::from_utf8_lossy(&child.stderr);
        assert!(!child.status.success() && errors.contains(message), "{does}: {errors}");
    }
}
