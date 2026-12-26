//! What the tests of every store ask of its bytes. `sg-store` includes this file, too.
use sg_vm::{BytesInfo, OutOfMemory, Store, Word};

/// Each register below this one holds some bytes.
const PIECES: usize = 6;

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

/// What the store should say.
#[derive(Clone)]
struct Plain {
    data: Vec<u8>,
    maximum: Option<u64>,
    detached: bool,
}

impl Plain {
    fn new(length: u64, maximum: Option<u64>) -> Self {
        Plain { data: vec![0; length as usize], maximum, detached: false }
    }

    fn info(&self) -> BytesInfo {
        BytesInfo { length: self.data.len() as u64, maximum: self.maximum, detached: self.detached }
    }

    fn holds(&self, at: u64, count: u64) -> bool {
        at.checked_add(count).is_some_and(|end| end <= self.data.len() as u64)
    }
}

/// Random steps on some bytes and on plain vectors.
pub fn against_vectors<S: Store>(store: &S, seed: u64, steps: u32) {
    let registers = store.registers();
    registers[..PIECES].iter().for_each(|cell| cell.set(S::V::undefined()));
    store.set_top(PIECES);
    let mut random = Numbers(seed);
    let mut plain: Vec<Plain> = Vec::new();
    for cell in &registers[..PIECES] {
        cell.set(store.new_bytes(9, Some(40)).expect("room"));
        plain.push(Plain::new(9, Some(40)));
    }
    for step in 0..steps {
        let (i, j) = (random.below(PIECES as u64) as usize, random.below(PIECES as u64) as usize);
        let (cell, length) = (&registers[i], random.below(50));
        let maximum = (random.below(2) == 0).then(|| length + random.below(9));
        // Mostly inside; now and then so far out that adding to it overflows.
        let place = |random: &mut Numbers| if random.below(20) == 0 { u64::MAX - random.below(9) } else { random.below(45) };
        let (at, to) = (place(&mut random), place(&mut random));
        match random.below(8) {
            0 => {
                cell.set(store.new_bytes(length, maximum).expect("room"));
                plain[i] = Plain::new(length, maximum);
            }
            1 => {
                let old = &mut plain[i];
                let fits = !old.detached && old.maximum.is_some_and(|most| length <= most);
                assert_eq!(store.set_bytes_length(cell, length), Ok(fits), "step {step}");
                if fits {
                    old.data.resize(length as usize, 0);
                }
            }
            2 if i != j => {
                let moved = store.transfer_bytes(cell, length, maximum).expect("room");
                assert_eq!(moved.is_none(), plain[i].detached, "step {step}");
                if let Some(moved) = moved {
                    registers[j].set(moved);
                    let emptied = Plain { data: Vec::new(), maximum: plain[i].maximum.map(|_| 0), detached: true };
                    let mut data = std::mem::replace(&mut plain[i], emptied).data;
                    data.resize(length as usize, 0);
                    plain[j] = Plain { data, maximum, detached: false };
                }
            }
            2 | 3 => {
                let fits = plain[i].holds(at, length) && plain[j].holds(to, length);
                assert_eq!(store.copy_bytes((cell.get(), at), (registers[j].get(), to), length), fits, "step {step}");
                if fits {
                    let copy = plain[i].data[at as usize..(at + length) as usize].to_vec();
                    plain[j].data[to as usize..(to + length) as usize].copy_from_slice(&copy);
                }
            }
            _ => {
                let value = u64::from(step).wrapping_mul(0x0123_4567_89AB_CDEF);
                let fits = plain[i].holds(at, 8);
                assert_eq!(store.write_bytes(cell.get(), at, value.to_le_bytes()), fits, "step {step}");
                if fits {
                    plain[i].data[at as usize..at as usize + 8].copy_from_slice(&value.to_le_bytes());
                }
            }
        }
        for (cell, plain) in registers.iter().zip(&plain) {
            assert_eq!(store.bytes_info(cell.get()), plain.info(), "step {step}");
            for at in 0..=plain.data.len() {
                assert_eq!(store.read_bytes(cell.get(), at as u64).map(|[b]| b), plain.data.get(at).copied(), "step {step}");
            }
            let word = plain.holds(at, 4).then(|| plain.data[at as usize..at as usize + 4].to_vec());
            assert_eq!(store.read_bytes::<4>(cell.get(), at).map(Vec::from), word, "step {step}");
        }
    }
}

/// Fills all the room there is for maximums. `store` has at least 100 registers.
pub fn maximums_of(store: &impl Store) {
    let registers = store.registers();
    let most: u64 = 1 << 34;
    let fill = || {
        let mut made = 0;
        while let Ok(bytes) = store.new_bytes(0, Some(most)) {
            registers[made].set(bytes);
            made += 1;
            store.set_top(made);
        }
        made
    };
    let made = fill();
    assert_eq!(made as u64 * most, 1 << 40);
    // One given away with its maximum makes no room, one given away without it does.
    let moved = store.transfer_bytes(&registers[0], 0, Some(most)).expect("the same maximum").expect("not detached");
    registers[0].set(moved);
    assert_eq!(store.new_bytes(0, Some(most)).err(), Some(OutOfMemory));
    let moved = store.transfer_bytes(&registers[0], 0, None).expect("no maximum").expect("not detached");
    registers[0].set(moved);
    registers[0].set(store.new_bytes(0, Some(most)).expect("room for one"));
    assert_eq!(store.new_bytes(0, Some(most)).err(), Some(OutOfMemory));
    assert!(store.new_bytes(100, None).is_ok(), "one without a maximum is not concerned");
    store.set_top(0);
    assert_eq!(fill(), made);
}
