//! The table of a map or set, in the stand-in store, against a plain list that is searched from its start.
use sg_vm::model::Model;
use sg_vm::{Class, Cursor, Put, Room, Store, Word};
use std::cell::Cell;

/// Registers the test keeps its values in.
const TABLE: usize = 0;
const KEYS: usize = 1;
const KINDS: usize = 40;
const SCRATCH: usize = KEYS + KINDS;

/// A generator of numbers that need not be good, only the same each time.
struct Numbers(u64);

impl Numbers {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// Puts key `k` in its register: numbers, texts and objects by turns. A text and a number are made anew each time.
fn key<S: Store>(store: &S, k: usize) -> &Cell<S::V> {
    let cell = &store.registers()[KEYS + k];
    match k % 4 {
        0 => cell.set(S::V::number(k as f64)),
        1 => cell.set(S::V::from_f64(k as f64)),
        2 => cell.set(store.new_string(&[k as u16; 9]).expect("room")),
        _ if cell.get().is_undefined() => {
            let null = &store.registers()[SCRATCH];
            null.set(S::V::null());
            cell.set(store.new_object(null, Class::Ordinary, 0).expect("room"));
        }
        _ => {}
    }
    cell
}

/// `steps` random operations, and after each what every iterator would give next.
pub fn against_a_list<S: Store>(store: &S, seed: u64, steps: u32) {
    let registers = store.registers();
    registers[..=SCRATCH + 1].iter().for_each(|cell| cell.set(S::V::undefined()));
    store.set_top(SCRATCH + 2);
    registers[SCRATCH].set(S::V::null());
    registers[TABLE].set(store.new_object(&registers[SCRATCH], Class::Map, 0).expect("room"));
    let mut random = Numbers(seed);
    // The entries: number, key, value. And the iterators: the cursor, and the number they want next.
    let mut list: Vec<(u64, usize, i32)> = Vec::new();
    let mut added = 0;
    let mut walks = [(Cursor::default(), 0); 4];
    for step in 0..steps {
        let k = random.below(KINDS as u64) as usize;
        let at = list.iter().position(|entry| entry.1 == k);
        let cell = key(store, k);
        // More is added for a while, then more deleted, so that the table grows and shrinks.
        let adding = if step / 200 % 2 == 0 { 7 } else { 2 };
        match random.below(10) {
            9 if random.below(40) == 0 => {
                store.table_clear(registers[TABLE].get());
                list.clear();
            }
            n if n < adding => {
                registers[SCRATCH].set(S::V::int32(step as i32));
                assert_eq!(store.table_put(&registers[TABLE], cell, &registers[SCRATCH]), Ok(Put::Done));
                match at {
                    Some(at) => list[at].2 = step as i32,
                    None => {
                        list.push((added, k, step as i32));
                        added += 1;
                    }
                }
            }
            _ => {
                assert_eq!(store.table_remove(&registers[TABLE], cell), at.is_some(), "step {step}");
                at.map(|at| list.remove(at));
            }
        }
        let table = registers[TABLE].get();
        assert_eq!(store.table_len(table) as usize, list.len());
        let now = list.iter().find(|entry| entry.1 == k).map(|entry| entry.2);
        assert_eq!(store.table_get(table, cell.get()).map(|v| v.as_int32()), now.map(Some), "step {step}");
        let walk = &mut walks[random.below(4) as usize];
        let next = list.iter().find(|entry| entry.0 >= walk.1);
        match store.table_next(table, walk.0) {
            Some((found, value, after)) => {
                let &(number, k, v) = next.expect("the list has none left");
                assert_eq!(value.as_int32(), Some(v), "step {step}");
                match k % 4 {
                    0 | 1 => assert_eq!(found.as_int32(), Some(k as i32), "a number is kept in its one form"),
                    2 => store.with_string(found, |units| assert_eq!(units, [k as u16; 9])),
                    _ => assert_eq!(found.bits(), registers[KEYS + k].get().bits()),
                }
                *walk = (after, number + 1);
            }
            // This one is at the end. Another begins in its place.
            None => {
                assert_eq!(next, None, "step {step}");
                *walk = (Cursor::default(), 0);
            }
        }
    }
}

#[test]
fn a_table_does_what_a_list_would() {
    for seed in 1..=20 {
        against_a_list(&Model::new(64, 0), seed, 3000);
        against_a_list(&Model::new(64, 1), seed, 1000);
    }
}

/// The rules by which a table is made anew, as they were measured in Chrome 148 at its limit.
#[test]
fn a_table_has_room_as_in_chrome() {
    let room = |places, used, live| Room { places, used, live };
    assert_eq!(Room::NONE.for_one_more(Room::MOST), Some(Room::LEAST));
    assert_eq!(room(8, 7, 0).for_one_more(8), Some(8));
    // Doubled, unless half of the places are deleted entries'.
    assert_eq!(room(8, 8, 8).for_one_more(16), Some(16));
    assert_eq!(room(8, 8, 5).for_one_more(16), Some(16));
    assert_eq!(room(8, 8, 4).for_one_more(16), Some(8));
    assert_eq!(room(Room::MOST, Room::MOST, Room::MOST / 2 + 1).for_one_more(Room::MOST), None);
    assert_eq!(room(Room::MOST, Room::MOST, Room::MOST / 2).for_one_more(Room::MOST), Some(Room::MOST));
    // Halved once fewer than a quarter are live.
    assert_eq!(room(16, 16, 4).after_deletion(), 16);
    assert_eq!(room(16, 16, 3).after_deletion(), 8);
    assert_eq!(room(4, 4, 0).after_deletion(), 4);
}
