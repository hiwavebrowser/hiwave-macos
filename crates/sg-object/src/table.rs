//! The table of a map or set: entries of a key and a value in the order they were added, on the heap.
//!
//! A table is one object of values: [`HEAD`] slots of its own, then its places. An entry takes the next free place and
//! keeps it; a deleted one leaves a hole for its key. How large a table should be is the caller's to decide, who then
//! asks for [`rebuild`]. The map or set holds the table and the number its next entry gets; without a table it is
//! empty.
//!
//! Every entry has such a number, which only goes up, and whoever walks through the entries remembers the number wanted
//! next. So no change to the table, not even a new table, needs to know who is walking. As long as no hole was
//! squeezed out from between two entries a number follows from the place; a table where one was has a column for them.
//!
//! Above [`SCANNED`] places the keys are found through buckets: a data object with two for every place, each naming a
//! place and some bits of its key's hash. A deleted entry's bucket stays until a new entry can use it.
//!
//! Every function takes the innermost scope. Only [`rebuild`] allocates.

use crate::object::{BUCKETS_KIND, TABLE_KIND};
use sg_heap::{Local, OutOfMemory, Scope};
use sg_value::{Kind, Value};

// A table's own slots.
/// The buckets, or `undefined`.
const BUCKETS: u32 = 0;
const LIVE: u32 = 1;
/// The places taken, by holes too.
const USED: u32 = 2;
/// The first place that is not a hole, or `USED`.
const FIRST: u32 = 3;
/// The number of the entry in place 0. Not kept up in a table with a column of numbers.
const BASE: u32 = 4;
const HEAD: u32 = 5;

/// In a table with this many places or fewer the keys are compared one after the other.
const SCANNED: u32 = 8;
/// A bucket has 24 bits for the place.
pub const MOST_PLACES: u32 = 1 << 24;

/// What a table cannot know about its keys. Two keys with the same bits are always the same key; the caller has given
/// numbers one form.
pub trait Keys {
    /// The same for keys that are the same.
    fn hash(&self, scope: &Scope<Value>, key: Local) -> u32;
    /// Whether two strings or two bigints with different bits are the same key.
    fn equal(&self, scope: &Scope<Value>, a: Local, b: Local) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub places: u32,
    pub used: u32,
    pub live: u32,
}

/// An entry as [`next`] finds it. The values are stale after the next allocation.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub place: u32,
    pub number: u64,
    pub key: Value,
    /// `undefined` in a set.
    pub value: Value,
}

/// Which columns a table has after its keys. The kind in its header says it.
#[derive(Clone, Copy)]
struct Columns {
    values: bool,
    numbers: bool,
}

impl Columns {
    fn of(scope: &Scope<Value>, table: Local) -> Columns {
        let kind = scope.kind(table) - TABLE_KIND;
        Columns { values: kind & 1 != 0, numbers: kind & 2 != 0 }
    }

    fn kind(self) -> u16 {
        TABLE_KIND + u16::from(self.values) + 2 * u16::from(self.numbers)
    }

    fn stride(self) -> u32 {
        1 + u32::from(self.values) + u32::from(self.numbers)
    }

    /// The slot of the key in `place`.
    fn key(self, place: u32) -> u32 {
        HEAD + place * self.stride()
    }

    fn value(self, place: u32) -> Option<u32> {
        self.values.then(|| self.key(place) + 1)
    }

    fn number(self, place: u32) -> u32 {
        self.key(place) + self.stride() - 1
    }
}

fn count(scope: &Scope<Value>, table: Local, slot: u32) -> u32 {
    scope.peek(table, slot).as_int32().expect("a count of the table") as u32
}

fn set_count(scope: &Scope<Value>, table: Local, slot: u32, count: u32) {
    scope.store_immediate(table, slot, Value::int32(count as i32));
}

/// An entry's number: below 2^53, so a double holds it exactly.
fn as_number(value: Value) -> u64 {
    value.as_int32().map(f64::from).or_else(|| value.as_f64()).expect("an entry's number") as u64
}

fn number_at(scope: &Scope<Value>, table: Local, columns: Columns, place: u32) -> u64 {
    if columns.numbers {
        as_number(scope.peek(table, columns.number(place)))
    } else {
        as_number(scope.peek(table, BASE)) + u64::from(place)
    }
}

// ---- buckets ----

/// A bucket that names no place. Kept as 0, which is what new ones hold.
const EMPTY: u32 = u32::MAX;

/// `place` with eight bits of the hash. Never [`EMPTY`]: those bits are not all ones.
fn bucket(place: u32, hash: u32) -> u32 {
    (hash >> 24).min(0xFE) << 24 | place
}

fn bucket_at(scope: &Scope<Value>, buckets: Local, at: u32) -> u32 {
    !((scope.data(buckets, at / 2) >> (32 * (at % 2))) as u32)
}

/// The buckets for `hash` in the order they are looked at.
fn probe(scope: &Scope<Value>, buckets: Local, hash: u32) -> impl Iterator<Item = u32> {
    let last = scope.slots(buckets) * 2 - 1;
    (0..=last).map(move |i| hash.wrapping_add(i) & last)
}

/// Names `place` in the first bucket for `hash` that names no entry. That of a deleted one will do: a key that is
/// deleted and added again and again has a single bucket, not a longer and longer row of them.
fn add_bucket(scope: &Scope<Value>, table: Local, columns: Columns, buckets: Local, hash: u32, place: u32) {
    let is_free = |&at: &u32| {
        let found = bucket_at(scope, buckets, at);
        found == EMPTY || scope.peek(table, columns.key(found % MOST_PLACES)) == Value::hole()
    };
    // At most half of them are taken.
    let at = probe(scope, buckets, hash).find(is_free).expect("a free bucket");
    let shift = 32 * (at % 2);
    let other = scope.data(buckets, at / 2) & !(u64::from(u32::MAX) << shift);
    scope.set_data(buckets, at / 2, other | u64::from(!bucket(place, hash)) << shift);
}

// ---- the table ----

pub fn size(scope: &Scope<Value>, table: Local) -> Size {
    let places = (scope.slots(table) - HEAD) / Columns::of(scope, table).stride();
    Size { places, used: count(scope, table, USED), live: count(scope, table, LIVE) }
}

/// The place of the entry with this key.
pub fn find(scope: &Scope<Value>, keys: &impl Keys, table: Local, key: Local) -> Option<u32> {
    let columns = Columns::of(scope, table);
    let wanted = scope.get(key);
    let by_content = matches!(wanted.kind(), Kind::String | Kind::BigInt);
    let is_here = |place: u32| {
        let held = scope.peek(table, columns.key(place));
        if held.bits() == wanted.bits() {
            return true;
        }
        by_content && held.kind() == wanted.kind() && {
            let inner = scope.child();
            let held = inner.load(table, columns.key(place));
            keys.equal(&inner, held, key)
        }
    };
    if !scope.peek(table, BUCKETS).is_heap_pointer() {
        return (count(scope, table, FIRST)..count(scope, table, USED)).find(|&place| is_here(place));
    }
    let hash = keys.hash(scope, key);
    let buckets = scope.load(table, BUCKETS);
    for at in probe(scope, buckets, hash) {
        let found = bucket_at(scope, buckets, at);
        if found == EMPTY {
            break;
        }
        let place = found % MOST_PLACES;
        if found == bucket(place, hash) && is_here(place) {
            return Some(place);
        }
    }
    None
}

/// The value of the entry in `place`: `undefined` in a set.
pub fn value(scope: &Scope<Value>, table: Local, place: u32) -> Value {
    Columns::of(scope, table).value(place).map_or(Value::undefined(), |slot| scope.peek(table, slot))
}

pub fn set_value(scope: &Scope<Value>, table: Local, place: u32, value: Local) {
    if let Some(slot) = Columns::of(scope, table).value(place) {
        scope.store(table, slot, value);
    }
}

/// Adds an entry after the last. The table has a free place and no entry with this key, and `number` is the one its
/// map or set gives next.
pub fn append(scope: &Scope<Value>, keys: &impl Keys, table: Local, key: Local, value: Local, number: u64) {
    let columns = Columns::of(scope, table);
    let place = count(scope, table, USED);
    assert!(place < size(scope, table).places, "a table with a free place");
    if scope.peek(table, BUCKETS).is_heap_pointer() {
        let inner = scope.child();
        let hash = keys.hash(&inner, key);
        let buckets = inner.load(table, BUCKETS);
        add_bucket(&inner, table, columns, buckets, hash, place);
    }
    scope.store(table, columns.key(place), key);
    set_value(scope, table, place, value);
    if columns.numbers {
        scope.store_immediate(table, columns.number(place), Value::number(number as f64));
    } else {
        debug_assert_eq!(number_at(scope, table, columns, place), number, "numbers follow the places");
    }
    set_count(scope, table, USED, place + 1);
    set_count(scope, table, LIVE, count(scope, table, LIVE) + 1);
}

/// Deletes the entry in `place`, which leaves a hole.
pub fn remove(scope: &Scope<Value>, table: Local, place: u32) {
    let columns = Columns::of(scope, table);
    scope.store_immediate(table, columns.key(place), Value::hole());
    if let Some(slot) = columns.value(place) {
        scope.store_immediate(table, slot, Value::hole());
    }
    set_count(scope, table, LIVE, count(scope, table, LIVE) - 1);
    if place == count(scope, table, FIRST) {
        // A table that always loses its oldest entry is not searched from its start each time.
        set_count(scope, table, FIRST, live_from(scope, table, columns, place));
    }
}

/// The first place from `place` on that is not a hole, or the number of places taken.
fn live_from(scope: &Scope<Value>, table: Local, columns: Columns, place: u32) -> u32 {
    let used = count(scope, table, USED);
    (place..used).find(|&place| scope.peek(table, columns.key(place)) != Value::hole()).unwrap_or(used)
}

/// The first entry whose number is not below `number`. `hint` is the place where it may be; a wrong one costs time.
pub fn next(scope: &Scope<Value>, table: Local, number: u64, hint: u32) -> Option<Entry> {
    let columns = Columns::of(scope, table);
    let used = count(scope, table, USED);
    let number_at = |place| number_at(scope, table, columns, place);
    let from = if columns.numbers {
        // A hole keeps its number, so they go up from place to place.
        let is_it = |place: u32| {
            place <= used
                && (place == 0 || number_at(place - 1) < number)
                && (place == used || number_at(place) >= number)
        };
        if is_it(hint) {
            hint
        } else {
            let (mut low, mut high) = (0, used);
            while low < high {
                let middle = low + (high - low) / 2;
                if number_at(middle) < number {
                    low = middle + 1;
                } else {
                    high = middle;
                }
            }
            low
        }
    } else {
        number.saturating_sub(number_at(0)).min(used.into()) as u32
    };
    let place = live_from(scope, table, columns, from.max(count(scope, table, FIRST)));
    (place < used).then(|| Entry {
        place,
        number: number_at(place),
        key: scope.peek(table, columns.key(place)),
        value: value(scope, table, place),
    })
}

/// A table with `places` places, a power of two, that has the live entries of `old`, if there is one; otherwise it is
/// empty, for a map if `values` and else for a set. `next` is the number the map's or set's next entry gets. `old` is
/// left as it was, so running out of memory loses nothing.
pub fn rebuild<'s>(
    scope: &'s Scope<Value>,
    keys: &impl Keys,
    old: Option<Local>,
    values: bool,
    places: u32,
    next: u64,
) -> Result<Local<'s>, OutOfMemory> {
    let live = old.map_or(0, |old| count(scope, old, LIVE));
    assert!(places.is_power_of_two() && (live..=MOST_PLACES).contains(&places), "room for every entry");
    let base = match old {
        Some(old) if live > 0 => number_at(scope, old, Columns::of(scope, old), count(scope, old, FIRST)),
        _ => next,
    };
    // Whether the entries, and the one after them, have numbers that follow each other.
    let columns = Columns { values, numbers: next - base != u64::from(live) };
    let new = scope.alloc(columns.kind(), HEAD + places * columns.stride())?;
    if places > SCANNED {
        let buckets = scope.alloc_data(BUCKETS_KIND, places)?;
        scope.store(new, BUCKETS, buckets);
    }
    [LIVE, USED, FIRST].into_iter().for_each(|slot| set_count(scope, new, slot, 0));
    scope.store_immediate(new, BASE, Value::number(base as f64));
    if let Some(old) = old {
        let from = Columns::of(scope, old);
        assert_eq!(from.values, values, "a map's table stays a map's");
        for place in count(scope, old, FIRST)..count(scope, old, USED) {
            let each = scope.child();
            let key = each.load(old, from.key(place));
            if each.get(key) != Value::hole() {
                let value =
                    from.value(place).map_or_else(|| each.immediate(Value::undefined()), |slot| each.load(old, slot));
                append(&each, keys, new, key, value, number_at(&each, old, from, place));
            }
        }
    }
    Ok(new)
}

#[cfg(test)]
mod tests {
    use super::{append, bucket, bucket_at, find, next, probe, rebuild, remove, Keys, BUCKETS, EMPTY, MOST_PLACES};
    use crate::Seed;
    use sg_heap::{Config, Heap, Local, Scope};
    use sg_value::Value;

    struct Ints(Seed);

    impl Keys for Ints {
        fn hash(&self, scope: &Scope<Value>, key: Local) -> u32 {
            self.0.word(scope.get(key).bits())
        }

        fn equal(&self, _: &Scope<Value>, _: Local, _: Local) -> bool {
            false
        }
    }

    fn add(scope: &Scope<Value>, keys: &Ints, table: Local, int: i32, number: u64) {
        let each = scope.child();
        let key = each.immediate(Value::int32(int));
        append(&each, keys, table, key, key, number);
    }

    /// The entry with this key, and the buckets looked at to find it.
    fn search(scope: &Scope<Value>, keys: &Ints, table: Local, int: i32) -> (u32, usize) {
        let each = scope.child();
        let key = each.immediate(Value::int32(int));
        let place = find(&each, keys, table, key).expect("the key");
        let (hash, buckets) = (keys.hash(&each, key), each.load(table, BUCKETS));
        let before = probe(&each, buckets, hash).position(|at| bucket_at(&each, buckets, at) == bucket(place, hash));
        (place, 1 + before.expect("the key's bucket"))
    }

    /// Puts `ints` into a table with `places` places: the buckets looked at to find each once, and the keys in the
    /// order a walk gives them.
    fn looked_at(seed: Seed, places: u32, ints: &[i32]) -> (usize, Vec<i32>) {
        let heap: Heap<Value> = Heap::new(Config::default());
        let scope = heap.scope();
        let keys = Ints(seed);
        let table = rebuild(&scope, &keys, None, false, places, 0).unwrap();
        (0..).zip(ints).for_each(|(number, &int)| add(&scope, &keys, table, int, number));
        let walk = (0..ints.len() as u32).map(|n| next(&scope, table, n.into(), n).unwrap().key.as_int32().unwrap());
        (ints.iter().map(|&int| search(&scope, &keys, table, int).1).sum(), walk.collect())
    }

    /// Keys chosen to share a bucket under one seed make every search long. Under another seed they are keys like any
    /// others, and the order of a walk, all that a program is shown, is the same under every seed.
    #[test]
    fn keys_chosen_for_one_seed_are_harmless_under_another() {
        let known = Seed::new(7);
        let in_one = |int: &i32| known.word(Value::int32(*int).bits()) % 2048 == 0;
        let chosen: Vec<i32> = (0..).filter(in_one).take(1024).collect();
        let (looked, walk) = looked_at(known, 1024, &chosen);
        assert_eq!(looked, 1024 * 1025 / 2, "each behind all that were added before");
        assert_eq!(walk, chosen);
        for seed in 100..200 {
            let (looked, walk) = looked_at(Seed::new(seed), 1024, &chosen);
            // By chance 1.5 for each key.
            assert!(looked < 1024 * 2, "seed {seed}: {looked}");
            assert_eq!(walk, chosen);
        }
    }

    /// What a cache does with the entry that is used most.
    #[test]
    fn a_key_deleted_and_added_again_and_again_is_found_as_fast_as_before() {
        for seed in 0..20 {
            let heap: Heap<Value> = Heap::new(Config::default());
            let scope = heap.scope();
            let keys = Ints(Seed::new(seed));
            let table = rebuild(&scope, &keys, None, false, 1024, 0).unwrap();
            (0..600).for_each(|n| add(&scope, &keys, table, n, n as u64));
            for number in 600..1024 {
                remove(&scope, table, search(&scope, &keys, table, 5).0);
                add(&scope, &keys, table, 5, number);
            }
            let longest = (0..600).map(|int| search(&scope, &keys, table, int).1).max();
            assert!(longest < Some(50), "seed {seed}: {longest:?} buckets");
        }
    }

    #[test]
    fn a_taken_bucket_is_never_an_empty_one() {
        for place in [0, 1, MOST_PLACES - 1] {
            for hash in [0, 0xFE00_0000, 0xFF00_0000, u32::MAX] {
                let taken = bucket(place, hash);
                assert!(taken != EMPTY && taken % MOST_PLACES == place, "{place} {hash:x}");
            }
        }
    }
}
