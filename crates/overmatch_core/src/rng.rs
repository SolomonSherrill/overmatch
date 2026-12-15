//! Seeded RNG owned by the simulation.

use rand_chacha::ChaCha8Rng;
use rand_core::{Rng, SeedableRng};

#[derive(Clone)]
pub struct SimRng {
    inner: ChaCha8Rng,
}

/// Seed and position in the stream (the generator's own `Debug` hides both, and the state
/// hash needs them).
impl std::fmt::Debug for SimRng {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "SimRng({:?}, {}, {})",
            self.inner.get_seed(),
            self.inner.get_stream(),
            self.inner.get_word_pos()
        )
    }
}

impl SimRng {
    pub fn new(seed: u64) -> Self {
        SimRng {
            inner: ChaCha8Rng::seed_from_u64(seed),
        }
    }
    /// Uniform in [0, 1).
    pub fn f32(&mut self) -> f32 {
        (self.inner.next_u32() >> 8) as f32 * (1.0 / 16_777_216.0)
    }
    /// Uniform in [0, 1).
    pub fn f64(&mut self) -> f64 {
        (self.inner.next_u64() >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)
    }
    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.f32()
    }
    /// Approximately normal (sum of uniforms), mean 0, sd 1.
    pub fn normal(&mut self) -> f32 {
        let mut s = 0.0;
        for _ in 0..4 {
            s += self.f32();
        }
        (s - 2.0) * 1.732_050_8
    }
    pub fn u64(&mut self) -> u64 {
        self.inner.next_u64()
    }
}
