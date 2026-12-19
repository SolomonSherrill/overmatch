//! Shells with a charge in them: the fuze that sets it off, and the case that flies apart.
//!
//! The fuze is in the base. It arms as the shell first touches something (a plate, the ground, someone,
//! another body) and sets the charge off after a delay, wherever it is by then. What is left of the shell becomes the case round the charge:
//! see `blast` for the rest.

use crate::blast::Casing;
use crate::data::{Fuze, MatId};
use crate::geom::V2;
use crate::sim::Sim;
use std::collections::{BTreeMap, BTreeSet};

/// The parts of a pad that go off one by one are about this wide, mm. (Not a number of cells.)
const LUMP_MM: f64 = 24.0;

/// The fuzes that have armed.
#[derive(Clone, Default, PartialEq)]
pub struct Fuzes {
    /// When each goes off, by the number of its body. (Never: it has been, or the piece
    /// does not have the base with the fuze.)
    armed: BTreeMap<u32, f64>,
    burst: BTreeSet<u32>,
    /// Filler squashed against what a squash head has hit, by the number of the shell: where, kg.
    pads: BTreeMap<u32, Vec<(V2, f64)>>,
}

// (Written out by hand so that the pads show only where there are some: the state hash of a run
// without a squash head stays what it was before squash heads.)
impl std::fmt::Debug for Fuzes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("Fuzes");
        d.field("armed", &self.armed).field("burst", &self.burst);
        if !self.pads.is_empty() {
            d.field("pads", &self.pads);
        }
        d.finish()
    }
}

impl Fuzes {
    /// No fuze has ever armed.
    pub(crate) fn is_none(&self) -> bool {
        self.armed.is_empty() && self.burst.is_empty() && self.pads.is_empty()
    }

    /// A piece has come off a shell: the fuze goes on running in the one that has the base of it, and
    /// the other has none.
    pub(crate) fn pass_on(&mut self, from: u32, to: u32, with_base: bool) {
        if let Some(&when) = self.armed.get(&from) {
            let (gone, left) = if with_base {
                (when, f64::MAX)
            } else {
                (f64::MAX, when)
            };
            self.armed.insert(to, gone);
            self.armed.insert(from, left);
        }
    }

    /// Did this body go off (and not just break up)?
    pub(crate) fn has_burst(&self, body: u32) -> bool {
        self.burst.contains(&body)
    }
}

impl Sim {
    /// How long until the next fuze, s.
    pub(crate) fn fuze_dt(&self) -> f64 {
        let next = self.fuzes.armed.values().copied();
        next.fold(f64::MAX, f64::min) - self.time
    }

    /// Will body `si`'s own fuze set it off: a shell, or the piece of one with its base, with a fuze
    /// that has not gone yet (or arms as it first touches something)?
    pub(crate) fn fuze_will_go(&self, si: usize) -> bool {
        let b = &self.bodies[si];
        let has = !b.shell_id.is_empty()
            && self
                .data
                .shell(&b.shell_id)
                .is_some_and(|s| s.fuze.is_some());
        has && self.fuzes.armed.get(&b.id).is_none_or(|&t| t < f64::MAX)
    }

    /// Body `si` has touched something: arm its fuze, if it has one that has not armed yet.
    pub(crate) fn arm_fuze(&mut self, si: usize) {
        let b = &self.bodies[si];
        if !b.alive || b.shell_id.is_empty() {
            return;
        }
        if let Some(f) = self.data.shell(&b.shell_id).and_then(|s| s.fuze) {
            let when = self.time + f.delay_ms * 1e-3;
            self.fuzes.armed.entry(b.id).or_insert(when);
        }
    }

    /// Arm the fuzes of shells that have touched a plate, and set off what is due. (Those that touch
    /// people, the ground or another body are armed as they do.)
    pub(crate) fn step_fuzes(&mut self) {
        for si in 0..self.bodies.len() {
            if self.bodies[si].ever_contact {
                self.arm_fuze(si);
            }
        }
        let due = |(&id, &t): (&u32, &f64)| (t <= self.time).then_some(id);
        let due: Vec<u32> = self.fuzes.armed.iter().filter_map(due).collect();
        for id in due {
            self.fuzes.armed.insert(id, f64::MAX);
            let here = |b: &crate::shell::Body| b.id == id && b.alive && !b.exited;
            match self.bodies.iter().position(here) {
                Some(si) => {
                    self.burst(si);
                }
                // (All of it is squashed against the plate: the pad goes off on its own.)
                None => {
                    self.pad_goes_off(id, &[]);
                }
            }
        }
    }

    /// Cell `ci` of shell `si` has failed. True: it is the soft filler of a squash head, and stays
    /// where it is as part of the pad on the armor's face (rather than flying off).
    pub(crate) fn squash(&mut self, si: usize, ci: usize) -> bool {
        let (b, c) = (&self.bodies[si], &self.bodies[si].cells[ci]);
        if b.shell_id.is_empty() || !self.props[c.mat as usize].beside_fire {
            return false;
        }
        let fuze = self.data.shell(&b.shell_id).and_then(|s| s.fuze);
        if !fuze.is_some_and(|f| f.squash) {
            return false;
        }
        // (It goes on the way it was going until it meets the armor, and spreads there.)
        let mut at = b.cell_world(c);
        let dir = b.point_vel(at).norm();
        let cell = self.cell_mm;
        let reach = self.data.shell(&b.shell_id).map_or(0.0, |s| s.length_mm);
        for n in 0..(reach / cell).ceil() as usize {
            let q = at + dir * (n as f64 * cell);
            let solid = self.grid.cell_at(q.x, q.y);
            if solid.is_some_and(|(i, j)| self.grid.mat[self.grid.idx(i, j)] != crate::data::AIR) {
                at = q - dir * cell;
                break;
            }
        }
        self.fuzes.pads.entry(b.id).or_default().push((at, c.mass));
        true
    }

    /// The pad that shell `id` left on the armor goes off, in lumps where it lies; `with` is the
    /// charge still in the shell and its case. False: there was nothing, or too little, to go off.
    fn pad_goes_off(&mut self, id: u32, with: &[(V2, f64, MatId, Vec<Casing>)]) -> bool {
        let pad = self.fuzes.pads.remove(&id).unwrap_or_default();
        let filler = with.first().map(|w| w.2).or_else(|| {
            let ex = self
                .data
                .materials
                .iter()
                .position(|m| m.detonates.is_some());
            ex.map(|n| (n + 1) as MatId)
        });
        let Some(filler) = filler else {
            return false;
        };
        // Each lump of the pad, and the cells it lies on.
        let mut lumps: BTreeMap<(i32, i32), (f64, V2, BTreeSet<usize>)> = BTreeMap::new();
        let cell = self.cell_mm;
        for (p, kg) in pad {
            let n = |x: f64| (x / LUMP_MM).floor() as i32;
            let l = lumps.entry((n(p.x), n(p.y))).or_default();
            l.0 += kg;
            l.1 = l.1 + p * kg;
            for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0), (0.0, 0.0)] {
                let Some((i, j)) = self.grid.cell_at(p.x + dx * cell, p.y + dy * cell) else {
                    continue;
                };
                let k = self.grid.idx(i, j);
                if self.grid.mat[k] != crate::data::AIR {
                    l.2.insert(k);
                }
            }
        }
        let lumps = lumps
            .into_values()
            .map(|(kg, sum, on)| (sum * (1.0 / kg), kg, on.into_iter().collect::<Vec<_>>()));
        let mut charges: Vec<(V2, f64, Vec<Casing>, Vec<usize>)> = with
            .iter()
            .map(|w| (w.0, w.1, w.3.clone(), Vec::new()))
            .collect();
        charges.extend(lumps.map(|(at, kg, on)| (at, kg, Vec::new(), on)));
        let kg: f64 = charges.iter().map(|c| c.1).sum();
        let least = self.data.mat(filler).detonates.as_ref();
        if least.is_none_or(|d| kg < d.least_kg as f64) {
            return false;
        }
        self.fuzes.burst.insert(id);
        for (at, kg, case, on) in charges {
            self.explode_on(at, kg, filler, &case, &on);
        }
        true
    }

    /// The charge in a shell goes off and takes the shell with it. False: it has no charge that goes
    /// off, or it is not a shell with a fuze.
    pub(crate) fn burst(&mut self, si: usize) -> bool {
        let shell = self.data.shell(&self.bodies[si].shell_id);
        let Some(Fuze { fragment_mm, .. }) = shell.and_then(|s| s.fuze) else {
            return false;
        };
        let id = self.bodies[si].id;
        let Some((at, kg, filler)) = self.body_filler(si) else {
            // (Nothing left inside: what was squashed against the plate goes off all the same.)
            if self.fuzes.pads.contains_key(&id) && self.pad_goes_off(id, &[]) {
                self.note_gone_through(si);
                self.bodies[si].alive = false;
                return true;
            }
            return false;
        };
        let least = self.data.mat(filler).detonates.as_ref();
        let pad_kg: f64 = self
            .fuzes
            .pads
            .get(&id)
            .map_or(0.0, |p| p.iter().map(|b| b.1).sum());
        if least.is_none_or(|d| kg + pad_kg < d.least_kg as f64) {
            return false;
        }
        self.note_gone_through(si);
        // A liner becomes a jet first: what it takes of the charge is not in the blast, and the rest
        // of the shell is pushed back by as much as it takes forward.
        let (jet_j, jet_n_s) = self.form_jet(si, filler);
        let mut kg = kg;
        let mut recoil = V2::ZERO;
        if jet_j > 0.0 {
            let d = self.data.mat(filler).detonates.clone().expect("goes off");
            let case_kg: f64 = self.bodies[si]
                .cells
                .iter()
                .filter(|c| c.alive && c.mat != filler)
                .map(|c| c.mass)
                .sum();
            recoil = -self.bodies[si].dir() * (jet_n_s / case_kg.max(1e-12));
            let used_j =
                (jet_j + 0.5 * jet_n_s * jet_n_s / case_kg.max(1e-12)) / d.push_share as f64;
            self.ledger.blast_j += used_j;
            kg = (kg - used_j / (d.energy_mj_kg as f64 * 1e6)).max(0.0);
        }
        let b = &self.bodies[si];
        let mut pieces: BTreeMap<(i32, i32, MatId), (f64, V2)> = BTreeMap::new();
        for c in b.cells.iter().filter(|c| c.alive && c.mat != filler) {
            let n = |x: f64| (x / fragment_mm).floor() as i32;
            let p = pieces.entry((n(c.a), n(c.b), c.mat)).or_default();
            *p = (p.0 + c.mass, p.1 + b.cell_world(c) * c.mass);
        }
        // (The gas flies apart from where it is: what the charge had of the shell's motion goes to the case.)
        let case_kg: f64 = pieces.values().map(|p| p.0).sum();
        let passed_on = b.point_vel(at) * (kg / case_kg.max(1e-12));
        let case: Vec<Casing> = pieces
            .into_iter()
            .map(|((_, _, mat), (kg, sum))| {
                let at = sum * (1.0 / kg);
                let vel = b.point_vel(at) + passed_on + recoil;
                Casing { at, mat, kg, vel }
            })
            .collect();
        self.bodies[si].alive = false;
        if self.fuzes.pads.contains_key(&id) {
            return self.pad_goes_off(id, &[(at, kg, filler, case)]);
        }
        self.fuzes.burst.insert(id);
        self.explode(at, kg, filler, &case);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shell that breaks has one fuze still, in the part with the base.
    #[test]
    fn the_fuze_stays_with_the_base() {
        for (with_base, has_it) in [(true, 2), (false, 1)] {
            let mut f = Fuzes::default();
            f.armed.insert(1, 5e-3);
            f.pass_on(1, 2, with_base);
            let live: Vec<_> = f.armed.iter().filter(|a| *a.1 < f64::MAX).collect();
            assert_eq!(live, [(&has_it, &5e-3)]);
        }
    }
}
