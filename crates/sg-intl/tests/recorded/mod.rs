//! What the programs in chrome148/record.js count and draw with.

pub struct Hash(pub u32);

impl Hash {
    pub fn new() -> Self {
        Hash(2_166_136_261)
    }

    pub fn put(&mut self, x: u32) {
        for part in [x & 255, x >> 8] {
            self.0 = (self.0 ^ part).wrapping_mul(16_777_619);
        }
    }
}

pub struct Random(pub u32);

impl Random {
    pub fn next(&mut self, n: u32) -> u32 {
        self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (self.0 >> 8) % n
    }
}
