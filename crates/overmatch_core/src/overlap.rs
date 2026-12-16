//! Checking that bodies and plate material do not share space (for tests and tools).

use crate::AIR;
use crate::geom::V2;
use crate::sim::Sim;

/// A grid cell that holds more than fits: part of a moving body and too much plate.
#[derive(Clone, Copy, Debug)]
pub struct Overlap {
    /// Index of the body.
    pub body: usize,
    /// Centre of the cell, mm.
    pub at: V2,
    /// The body is cutting this cell (otherwise nothing has touched it).
    pub cut: bool,
    /// Share of the cell that body and material both claim (0..1).
    pub excess: f64,
}

/// Every cell that a moving body shares with solid material.
pub fn overlaps(sim: &mut Sim) -> Vec<Overlap> {
    let mut out = Vec::new();
    for b in &mut sim.bodies {
        b.fresh_shape();
    }
    let g = &sim.grid;
    for (body, b) in sim.bodies.iter().enumerate() {
        if !b.alive || b.exited || b.asleep {
            continue;
        }
        let fr = b.frame();
        let r = b.radius() + 1.5 * sim.cell_mm;
        let span = |c: f64, n: usize| {
            let at = |x: f64| ((x / sim.cell_mm).max(0.0) as usize).min(n - 1);
            at(c - r)..at(c + r) + 1
        };
        for j in span(fr.com.y, g.h) {
            for i in span(fr.com.x, g.w) {
                let k = g.idx(i, j);
                if g.mat[k] == AIR {
                    continue;
                }
                let at = g.center_mm(i, j);
                let solid = (g.cover[k] * (1.0 - g.eat[k].clamp(0.0, 1.0))) as f64;
                let excess = b.share_of_cell(&fr, at) + solid - 1.0;
                if excess > 1e-6 {
                    let cut = g.eat[k] > 0.0;
                    out.push(Overlap {
                        body,
                        at,
                        cut,
                        excess,
                    });
                }
            }
        }
    }
    out
}
