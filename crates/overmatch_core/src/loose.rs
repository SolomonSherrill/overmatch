//! Filler in a loose piece: a shell whose fuze is gone with its base, a round knocked out of its
//! rack, a broken-off part. It follows the rules of filler in a rack (see `Detonates`): a hard
//! enough blow, heat right through it (see `find_fires`), or time beside a fire sets it off, with or
//! without a fuze.

use crate::fire::Striker;
use crate::sim::Sim;
use std::collections::BTreeMap;

/// What loose filler has been through so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loose {
    /// What one fragment or body (first: which, as `Fire` counts it) has left in the filler of
    /// a loose piece (second: its body number), J.
    struck: BTreeMap<(u64, u32), f64>,
    /// How long each piece with filler has been beside a fire, and may be, s.
    beside: BTreeMap<u32, (f32, f32)>,
    /// Pieces that go off this step.
    due: Vec<u32>,
}

impl Loose {
    /// Nothing loose with filler in it has ever been struck or near a fire.
    pub(crate) fn is_none(&self) -> bool {
        *self == Loose::default()
    }

    /// A new shot: blows add up within one, as `Fire::new_shot` has it.
    pub(crate) fn new_shot(&mut self) {
        self.struck.clear();
    }
}

fn key(by: Striker) -> u64 {
    match by {
        Striker::Fragment(id) => id as u64,
        Striker::Body(id) => 1 << 32 | id as u64,
    }
}

impl Sim {
    /// A blow has turned `joules` of motion into something else where body `si` was struck.
    /// Half of it is taken to be left in `si` (the rest in what struck it), spread over its mass:
    /// what falls on its filler counts as what a fragment leaves in filler in a rack, and
    /// what one striker leaves there in one shot adds up, as it does there. (A shell whose own
    /// fuze is still to go off is left to it: what it meets on its way, plates included, does not
    /// set its filler off.)
    pub(crate) fn blow_loose(&mut self, si: usize, by: Striker, joules: f64) {
        if joules <= 0.0 {
            return;
        }
        let b = &self.bodies[si];
        if !b.alive || b.exited || self.no_filler.contains(&b.id) || self.fuze_will_go(si) {
            return;
        }
        let Some((_, kg, m)) = self.filler_of(si) else {
            return;
        };
        let most = self.props[m as usize].ignite_j as f64;
        if most <= 0.0 {
            return;
        }
        let id = self.bodies[si].id;
        let left = 0.5 * joules * kg / self.bodies[si].mass.max(1e-12);
        let sum = self.loose.struck.entry((key(by), id)).or_insert(0.0);
        *sum += left;
        if *sum > most && !self.loose.due.contains(&id) {
            self.loose.due.push(id);
        }
    }

    /// The filler in body `si`, as `body_filler`; a body found without any is remembered, since
    /// none ever comes back.
    fn filler_of(&mut self, si: usize) -> Option<(crate::geom::V2, f64, crate::data::MatId)> {
        let id = self.bodies[si].id;
        if self.no_filler.contains(&id) {
            return None;
        }
        let f = self.body_filler(si);
        if f.is_none() {
            self.no_filler.insert(id);
        }
        f
    }

    /// Set off what is due. (Filler hot right through is lit as a burning piece is, by
    /// `find_fires`, and goes off as `burn_bodies` gets to it.)
    pub(crate) fn step_loose(&mut self) {
        if self.loose.due.is_empty() {
            return;
        }
        for id in std::mem::take(&mut self.loose.due) {
            if let Some(si) = self
                .bodies
                .iter()
                .position(|b| b.id == id && b.alive && !b.exited)
            {
                self.set_off_loose(si);
            }
        }
    }

    /// Loose pieces with filler that lie beside a flame (a burning cell next to one of theirs)
    /// for long enough, more or less, go off, as filler in a rack does.
    pub(crate) fn loose_beside_fire(&mut self, dt: f32) {
        // (Where the fire is, as a box of cells: what is further away is not looked at.)
        let (mut lo, mut hi) = ((usize::MAX, usize::MAX), (0, 0));
        for &k in self.fire.spots.keys() {
            let (i, j) = self.grid.ij(k as usize);
            (lo, hi) = ((lo.0.min(i), lo.1.min(j)), (hi.0.max(i), hi.1.max(j)));
        }
        if lo.0 > hi.0 {
            return;
        }
        let cell = self.cell_mm;
        let (w, h) = (self.grid.w, self.grid.h);
        for si in 0..self.bodies.len() {
            let b = &self.bodies[si];
            if !b.alive || b.exited || self.no_filler.contains(&b.id) {
                continue;
            }
            let (at, r) = (b.com_world(), b.radius() / cell + 2.0);
            let (ci, cj) = (at.x / cell, at.y / cell);
            let off = ci + r < lo.0 as f64 || ci - r > hi.0 as f64 + 1.0;
            if off || cj + r < lo.1 as f64 || cj - r > hi.1 as f64 + 1.0 {
                continue;
            }
            let Some((_, _, m)) = self.filler_of(si) else {
                continue;
            };
            let b = &self.bodies[si];
            let f = b.frame();
            let near = b.shape.rim.iter().any(|&ci| {
                let p = f.world(&b.cells[ci as usize]);
                self.grid.cell_at(p.x, p.y).is_some_and(|(i, j)| {
                    let around = [(0, 0), (-1, 0), (1, 0), (0, -1), (0, 1)];
                    around.into_iter().any(|(di, dj): (i64, i64)| {
                        let (i, j) = (i as i64 + di, j as i64 + dj);
                        let inside = i >= 0 && j >= 0 && (i as usize) < w && (j as usize) < h;
                        inside && self.fire.burns_at(self.grid.idx(i as usize, j as usize))
                    })
                })
            });
            if !near {
                continue;
            }
            let id = b.id;
            let known = self.loose.beside.get(&id).copied();
            let (time, most) = known.unwrap_or_else(|| {
                let d = self.data.mat(m).detonates.as_ref();
                let (s, varies) = d.map_or((0.0, 0.0), |d| (d.beside_fire_s, d.varies));
                (0.0, s * (1.0 + varies * (2.0 * self.rng.f32() - 1.0)))
            });
            self.loose.beside.insert(id, (time + dt, most));
            if time + dt >= most && !self.loose.due.contains(&id) {
                self.loose.due.push(id);
            }
        }
    }

    /// The filler in body `si` goes off. A shell (or a piece of one) flies apart as its fuze would
    /// have burst it; anything else loses its filler to the explosion and stays as it is.
    pub(crate) fn set_off_loose(&mut self, si: usize) {
        let Some((at, kg, m)) = self.body_filler(si) else {
            return;
        };
        if self.burst(si) {
            return;
        }
        let props = &self.props;
        let b = &mut self.bodies[si];
        let mut lost = Vec::new();
        for (ci, c) in b.cells.iter_mut().enumerate() {
            if c.alive && props[c.mat as usize].beside_fire {
                c.alive = false;
                lost.push(ci);
            }
        }
        if b.alive_cells() == 0 {
            b.alive = false;
        } else {
            b.recompute_after_loss(&lost);
            self.part_body(si);
        }
        self.report.cells_destroyed += lost.len();
        self.go_off(at, kg, m);
    }
}
