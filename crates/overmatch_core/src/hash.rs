//! Deterministic state hashing (FNV-1a 64) for replay and determinism checks.

pub struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
}

/// Hashes text as it is formatted.
impl std::fmt::Write for Fnv {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.bytes(s.as_bytes());
        Ok(())
    }
}

impl Fnv {
    #[inline]
    pub fn u64(&mut self, v: u64) {
        for b in v.to_le_bytes() {
            self.0 ^= b as u64;
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }
    #[inline]
    pub fn f32(&mut self, v: f32) {
        self.u64(v.to_bits() as u64);
    }
    #[inline]
    pub fn f64(&mut self, v: f64) {
        self.u64(v.to_bits());
    }
    pub fn f32s(&mut self, v: &[f32]) {
        // Fold in chunks for speed; still order-dependent and exact.
        let mut acc: u64 = 0;
        for (i, x) in v.iter().enumerate() {
            acc = acc.rotate_left(5) ^ (x.to_bits() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            if i % 64 == 63 {
                self.u64(acc);
            }
        }
        self.u64(acc);
    }
    pub fn bytes(&mut self, v: &[u8]) {
        for &b in v {
            self.0 ^= b as u64;
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }
    pub fn finish(&self) -> u64 {
        self.0
    }
}
