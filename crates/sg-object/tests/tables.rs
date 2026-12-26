//! The table of a map or set against a plain list that is searched from its start. Run with `cargo test -p sg-object`.

use sg_heap::{Config, Heap, Local, Scope, OBJECT, STRING, SYMBOL};
use sg_object::table::{append, find, next, rebuild, remove, set_value, size, value, Keys, Size};
use sg_object::{object, Root, Seed, ShapeTable};
use sg_value::{Kind, Value};
use std::cell::Cell;

const TEXT: u16 = STRING | 1;
const HOLDER: u16 = OBJECT | 100;

/// Strings are one word here: their units, with the hash beside them.
struct ByWord {
    seed: Seed,
    /// Bits of a hash that are kept. With none every key falls into the same bucket.
    kept: u32,
    made: Cell<u32>,
}

impl ByWord {
    fn new(kept: u32) -> Self {
        ByWord { seed: Seed::new(7), kept, made: Cell::new(0) }
    }
}

impl Keys for ByWord {
    fn hash(&self, scope: &Scope<Value>, key: Local) -> u32 {
        let value = scope.get(key);
        self.kept
            & match value.kind() {
                Kind::String => self.seed.word(scope.data(key, 0)),
                Kind::Object => self.seed.word(object::identity(scope, key, &self.made).into()),
                Kind::Symbol => self.seed.word(scope.data(key, 0)),
                _ => self.seed.word(value.bits()),
            }
    }

    fn equal(&self, scope: &Scope<Value>, a: Local, b: Local) -> bool {
        scope.data(a, 0) == scope.data(b, 0)
    }
}

struct Numbers(u64);

impl Numbers {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

const KINDS: u32 = 60;

/// Key number `k`: numbers, strings made anew each time, symbols and objects by turns. The last two are kept in
/// `holder`.
fn key<'s>(scope: &'s Scope<Value>, shapes: &mut ShapeTable, holder: Local, k: u32) -> Local<'s> {
    match k % 4 {
        0 => scope.immediate(Value::number(f64::from(k))),
        1 => {
            let text = scope.alloc_data(TEXT, 1).unwrap();
            scope.set_data(text, 0, k.into());
            text
        }
        _ if scope.peek(holder, k).is_heap_pointer() => scope.load(holder, k),
        2 => {
            let symbol = scope.alloc_data(SYMBOL | 1, 1).unwrap();
            scope.set_data(symbol, 0, k.into());
            scope.store(holder, k, symbol);
            symbol
        }
        _ => {
            let shape = shapes.root(Root { proto: None, class: 0, inline_slots: 0 });
            let made = object::new(scope, shape, shapes, 0).unwrap();
            scope.store(holder, k, made);
            made
        }
    }
}

/// Random operations. The table is also made anew where no store would, at any size that has room, so that tables
/// with and without a column of numbers come and go under four walks.
fn against_a_list(seed: u64, stress: u32, kept: u32, values: bool, steps: i32) {
    let heap: Heap<Value> = Heap::new(Config { stress, nursery_bytes: 8 << 10, ..Config::default() });
    let keys = ByWord::new(kept);
    let mut shapes = ShapeTable::new();
    let scope = heap.scope();
    let holder = scope.alloc(HOLDER, KINDS).unwrap();
    let table = scope.immediate(Value::undefined());
    let mut random = Numbers(seed);
    let mut list: Vec<(u64, u32, i32)> = Vec::new();
    let mut number = 0;
    let mut walks = [(0, 0); 4];
    for step in 0..steps {
        let each = scope.child();
        let k = random.below(KINDS.into()) as u32;
        let wanted = key(&each, &mut shapes, holder, k);
        let at = list.iter().position(|entry| entry.1 == k);
        let there = each.get(table).is_heap_pointer();
        let room = if there { size(&each, table) } else { Size { places: 0, used: 0, live: 0 } };
        let remake = |least: u32, larger: u32| {
            let old = there.then_some(table);
            let places = least.max(1).next_power_of_two() << larger;
            let new = rebuild(&each, &keys, old, values, places, number).unwrap();
            each.assign(table, new);
        };
        match random.below(if step / 150 % 2 == 0 { 6 } else { 14 }) {
            0 if random.below(30) == 0 => {
                each.assign(table, each.immediate(Value::undefined()));
                list.clear();
            }
            0 => remake(room.live, random.below(3) as u32),
            1..=4 => {
                let given = each.immediate(Value::int32(step));
                match at {
                    Some(at) => {
                        set_value(&each, table, find(&each, &keys, table, wanted).expect("the key"), given);
                        list[at].2 = step;
                    }
                    None => {
                        assert!(!there || find(&each, &keys, table, wanted).is_none(), "step {step}");
                        if room.used == room.places {
                            remake(room.live + 1, random.below(2) as u32);
                        }
                        append(&each, &keys, table, wanted, given, number);
                        list.push((number, k, step));
                        number += 1;
                    }
                }
            }
            _ => {
                let place = there.then(|| find(&each, &keys, table, wanted)).flatten();
                assert_eq!(place.is_some(), at.is_some(), "step {step}");
                if let (Some(place), Some(at)) = (place, at) {
                    remove(&each, table, place);
                    list.remove(at);
                }
            }
        }
        if !each.get(table).is_heap_pointer() {
            continue;
        }
        assert_eq!(size(&each, table).live as usize, list.len(), "step {step}");
        let shown = |v: i32| if values { Value::int32(v) } else { Value::undefined() };
        let place = find(&each, &keys, table, wanted);
        let now = list.iter().find(|entry| entry.1 == k);
        assert_eq!(place.map(|place| value(&each, table, place)), now.map(|entry| shown(entry.2)), "step {step}");
        for walk in &mut walks {
            let expected = list.iter().find(|entry| entry.0 >= walk.0);
            // The hint is the right one, one from an earlier table, or nothing like either.
            let hint = if random.below(4) == 0 { random.below(200) as u32 } else { walk.1 };
            let found = next(&each, table, walk.0, hint);
            assert_eq!(found.map(|e| (e.number, e.value)), expected.map(|e| (e.0, shown(e.2))), "step {step}");
            match found {
                _ if random.below(3) == 0 => {}
                Some(entry) => {
                    let (held, k) = (each.checked(entry.key).expect("a live key"), expected.unwrap().1);
                    match k % 4 {
                        0 => assert_eq!(entry.key.as_int32(), Some(k as i32)),
                        1 | 2 => assert_eq!(each.data(held, 0), k.into()),
                        _ => assert_eq!(entry.key.bits(), each.peek(holder, k).bits()),
                    }
                    *walk = (entry.number + 1, entry.place + 1);
                }
                None => *walk = (0, 0),
            }
        }
    }
}

#[test]
fn a_table_does_what_a_list_would() {
    for seed in 1..=30 {
        against_a_list(seed, 0, u32::MAX, true, 3000);
        against_a_list(seed, 0, u32::MAX, false, 2000);
    }
}

#[test]
fn a_table_does_what_a_list_would_with_a_collection_at_every_allocation() {
    for seed in 1..=6 {
        against_a_list(seed, 1, u32::MAX, seed % 2 == 0, 1500);
    }
}

/// Every key in one bucket, and all in a few with the same bits beside the place.
#[test]
fn keys_with_the_same_hash_are_told_apart() {
    for seed in 1..=10 {
        against_a_list(seed, 0, 0, true, 2000);
        against_a_list(seed, 0, 3, seed % 2 == 0, 2000);
    }
}

fn filled<'s>(scope: &'s Scope<Value>, keys: &ByWord, places: u32, count: i32) -> Local<'s> {
    let table = rebuild(scope, keys, None, true, places, 0).unwrap();
    for i in 0..count {
        let each = scope.child();
        let int = each.immediate(Value::int32(i));
        append(&each, keys, table, int, int, i as u64);
    }
    table
}

fn listed(scope: &Scope<Value>, table: Local) -> Vec<(u64, i32)> {
    let mut at = (0, 0);
    let step = || {
        let entry = next(scope, table, at.0, at.1)?;
        at = (entry.number + 1, entry.place + 1);
        Some((entry.number, entry.key.as_int32().unwrap()))
    };
    std::iter::from_fn(step).collect()
}

/// A walk that has the numbers searched, while the entry it wants is deleted and its key added again.
#[test]
fn a_key_deleted_and_added_again_comes_at_its_new_place() {
    let heap: Heap<Value> = Heap::new(Config::default());
    let scope = heap.scope();
    let keys = ByWord::new(u32::MAX);
    let old = filled(&scope, &keys, 32, 20);
    [3, 4, 9].into_iter().for_each(|place| remove(&scope, old, place));
    let table = rebuild(&scope, &keys, Some(old), true, 32, 20).unwrap();
    let ten = scope.immediate(Value::int32(10));
    assert_eq!(next(&scope, table, 10, 31).map(|e| (e.number, e.place)), Some((10, 7)));
    remove(&scope, table, find(&scope, &keys, table, ten).unwrap());
    append(&scope, &keys, table, ten, ten, 20);
    assert_eq!(next(&scope, table, 10, 31).map(|e| (e.number, e.place)), Some((11, 8)), "the hole kept its number");
    assert_eq!(listed(&scope, table).last(), Some(&(20, 10)));
    assert!(next(&scope, table, 21, 0).is_none());
}

/// Once only the oldest entries are gone, the numbers follow each other again and need no column.
#[test]
fn a_table_that_lost_its_oldest_entries_is_no_larger_than_a_new_one() {
    let heap: Heap<Value> = Heap::new(Config::default());
    let scope = heap.scope();
    let keys = ByWord::new(u32::MAX);
    let old = filled(&scope, &keys, 16, 16);
    (0..9).for_each(|place| remove(&scope, old, place));
    let table = rebuild(&scope, &keys, Some(old), true, 16, 16).unwrap();
    assert_eq!(scope.slots(table), scope.slots(old));
    assert_eq!(listed(&scope, table), (9..16).map(|i| (i as u64, i)).collect::<Vec<_>>());
    remove(&scope, table, 3);
    let with_numbers = rebuild(&scope, &keys, Some(table), true, 16, 16).unwrap();
    assert_eq!(scope.slots(with_numbers), scope.slots(old) + 16);
}

#[test]
fn running_out_of_memory_leaves_the_table_as_it_was() {
    let heap: Heap<Value> = Heap::new(Config { max_old_bytes: 3 << 20, ..Config::default() });
    let scope = heap.scope();
    let keys = ByWord::new(u32::MAX);
    let table = filled(&scope, &keys, 1 << 14, 1 << 14);
    remove(&scope, table, 5);
    let before = (size(&scope, table), listed(&scope, table));
    // The first does not fit, of the second only the buckets do not.
    for places in [1 << 18, 1 << 17] {
        let inner = scope.child();
        assert!(rebuild(&inner, &keys, Some(table), true, places, 1 << 14).is_err(), "{places} places");
    }
    assert_eq!((size(&scope, table), listed(&scope, table)), before);
    let last = scope.immediate(Value::int32((1 << 14) - 1));
    assert_eq!(find(&scope, &keys, table, last), Some((1 << 14) - 1));
}

#[test]
fn an_object_keeps_its_identity() {
    let heap: Heap<Value> = Heap::new(Config { stress: 1, ..Config::default() });
    let scope = heap.scope();
    let mut shapes = ShapeTable::new();
    let made = Cell::new(0xFF_FFFE);
    let shape = shapes.root(Root { proto: None, class: 0, inline_slots: 4 });
    let objects: Vec<Local> = (0..3).map(|_| object::new(&scope, shape, &shapes, 0).unwrap()).collect();
    let given: Vec<u32> = objects.iter().map(|&o| object::identity(&scope, o, &made)).collect();
    assert_eq!(given, [0xFF_FFFF, 1, 2], "it starts again and is never 0");
    let one = scope.immediate(Value::int32(1));
    let data = sg_object::Attributes::DATA;
    for i in [0, 2, 1] {
        // An element, one past a hole, and a property that changes the shape.
        let index = sg_object::PropertyKey::index(i).unwrap();
        object::define_data(&scope, &mut shapes, objects[0], index, data, one).unwrap();
        object::define_data(&scope, &mut shapes, objects[0], sg_object::PropertyKey::string(i), data, one).unwrap();
        assert_eq!(object::identity(&scope, objects[0], &made), 0xFF_FFFF);
    }
    assert_eq!(object::elements(&scope, objects[0]), object::Elements::Holey);
}
