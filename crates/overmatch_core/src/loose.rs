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
                let marked = self.marks.body(id);
                let (was, n0) = (self.marks.begin(marked), self.removed_since_islands);
                self.marks.waves |= marked;
                self.set_off_loose(si);
                self.marks.end(was, self.removed_since_islands > n0);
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

#[cfg(test)]
mod tests {
    use crate::data::GameData;
    use crate::geom::V2;
    use crate::{EventKind, FireCommand, RangeSetup, Resolution, Sim, SimParams};

    fn explosions(sim: &Sim) -> usize {
        sim.events
            .iter()
            .filter(|e| matches!(e.kind, EventKind::Explosion { .. }))
            .count()
    }

    /// A fuzed APHE lying still at (2000, 1500), pointing right, whose fuze has armed (it has
    /// touched something), cut through between its base and its filler: the piece with the filler
    /// has lost the base and its fuze. Body numbers of (the piece with the base, the one with the
    /// filler).
    fn cut_apart(data: &GameData, cell_mm: f32) -> (Sim, u32, u32) {
        let setup = RangeSetup {
            terrain: Vec::new(),
            resolution: Resolution { cell_mm },
            plates: Vec::new(),
            dummies: Vec::new(),
            tanks: Vec::new(),
        };
        let mut sim = Sim::new(data, SimParams::test_range(), &setup, 3);
        let at = V2::new(2000.0, 1500.0);
        let round = FireCommand {
            shell: "aphe".into(),
            pos_mm: at,
            vel: V2::new(1e-3, 0.0),
            yaw_deg: 0.0,
        };
        assert!(sim.fire(&round));
        sim.arm_fuze(0);
        // (The filler starts 28 mm from the base, the fuze's part is the last 10 mm: cut 14 to 24.)
        let b = &mut sim.bodies[0];
        let rear = b.cells.iter().map(|c| c.a).fold(f64::MAX, f64::min);
        let cut = |a: f64| (14.0..24.0).contains(&(a - rear));
        let lost: Vec<usize> = (0..b.cells.len()).filter(|&i| cut(b.cells[i].a)).collect();
        for &i in &lost {
            b.cells[i].alive = false;
        }
        b.recompute_after_loss(&lost);
        sim.part_body(0);
        let filler = data.material_id("explosive").unwrap();
        let has = |b: &crate::shell::Body| b.cells.iter().any(|c| c.alive && c.mat == filler);
        let live: Vec<usize> = (0..sim.bodies.len())
            .filter(|&i| sim.bodies[i].alive)
            .collect();
        assert_eq!(live.len(), 2, "{cell_mm} mm: two pieces");
        let (with, without): (Vec<usize>, Vec<usize>) =
            live.into_iter().partition(|&i| has(&sim.bodies[i]));
        let (front, base) = (with[0], without[0]);
        assert!(
            sim.fuze_will_go(base),
            "{cell_mm} mm: the base keeps the fuze"
        );
        assert!(
            !sim.fuze_will_go(front),
            "{cell_mm} mm: the filler has none"
        );
        let ids = (sim.bodies[base].id, sim.bodies[front].id);
        (sim, ids.0, ids.1)
    }

    fn run(sim: &mut Sim, seconds: f64) {
        let end = sim.time + seconds;
        while sim.time < end {
            sim.step();
        }
    }

    /// A fuzed APHE broken so that its filler is on the piece without the base: the fuze goes on
    /// in the base, which holds no filler, and sets nothing off; the filler is a loose piece's and
    /// follows the loose rules. Left alone it stays whole; struck hard by a shot it goes off.
    #[test]
    fn filler_cut_off_from_its_fuze_follows_the_loose_rules() {
        let data = GameData::embedded();
        let filler = data.material_id("explosive").unwrap();
        for cell in crate::testing::cells() {
            // Left alone, past the fuze's delay and well after.
            let (mut sim, _, front) = cut_apart(&data, cell);
            run(&mut sim, 0.02);
            assert_eq!(explosions(&sim), 0, "{cell} mm: {:?}", sim.events);
            let piece = sim.bodies.iter().find(|b| b.id == front).unwrap();
            assert!(piece.alive, "{cell} mm");
            let kg: f64 = piece
                .cells
                .iter()
                .filter(|c| c.alive && c.mat == filler)
                .map(|c| c.mass)
                .sum();
            let least = data.mat(filler).detonates.as_ref().unwrap().least_kg as f64;
            assert!(kg >= least, "{cell} mm: {kg} kg");

            // Struck end on by AP at 800 m/s, as a round without a fuze is in tests/loose.rs.
            let (mut sim, _, front) = cut_apart(&data, cell);
            let shot = FireCommand {
                shell: "ap".into(),
                pos_mm: V2::new(2700.0, 1500.0),
                vel: V2::new(-800.0, 0.0),
                yaw_deg: 0.0,
            };
            assert!(sim.fire(&shot));
            run(&mut sim, 0.02);
            assert_eq!(explosions(&sim), 1, "{cell} mm: {:?}", sim.events);
            let piece = sim.bodies.iter().find(|b| b.id == front).unwrap();
            let left = piece
                .cells
                .iter()
                .filter(|c| c.alive && c.mat == filler)
                .count();
            assert!(
                !piece.alive || left == 0,
                "{cell} mm: {left} filler cells left"
            );
            assert!(sim.ledger.blast_j > 0.0, "{cell} mm");
        }
    }
}
