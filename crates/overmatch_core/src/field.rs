//! Per-cell arrays of the stress solver.

use std::ops::{Deref, DerefMut};

/// A per-cell array whose data starts at its own offset into a memory page. Large
/// allocations all start at a page boundary, and the solver stores to some of these
/// arrays and then loads from others at the same index: the CPU compares only the low
/// address bits at first, takes the load for a partial overlap with the store, and stalls.
#[derive(Clone, Debug)]
pub struct Field {
    v: Vec<f32>,
    start: usize,
}

/// Offset between consecutive slots, in values.
const STRIDE: usize = 208;

impl Field {
    /// `n` values `x`. `slot` sets the offset: arrays used together need different ones.
    pub fn new(n: usize, x: f32, slot: usize) -> Self {
        let start = slot * STRIDE;
        Self {
            v: vec![x; n + start],
            start,
        }
    }
}

impl Deref for Field {
    type Target = [f32];
    #[inline(always)]
    fn deref(&self) -> &[f32] {
        &self.v[self.start..]
    }
}

impl DerefMut for Field {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut [f32] {
        &mut self.v[self.start..]
    }
}
