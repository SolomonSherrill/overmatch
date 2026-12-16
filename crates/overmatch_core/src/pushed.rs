//! Plate material a penetrator pushes ahead of its nose, and how it leaves the plate.
//!
//! Part of what the nose cuts cannot get out backward: it rides ahead of the nose as rubble
//! (the body's "pool"). It comes free as the nose breaks through the rear face, piece by
//! piece: each bit sits on a spot of the nose's leading surface and leaves once that spot is
//! past the rear face of the plate the rubble came from and there is open air beside it. A
//! spot with something in front of it (the plug, a liner) squeezes its rubble out sideways
//! along the nose, or holds it until there is room.
//!
//! Its velocity is what the contact gave it where it was cut. A surface can only push along
//! its normal, and drag by friction; so rubble from the blunt front flies on at the nose's
//! speed, and rubble from the slanting sides is wedged outward while the nose slides past
//! under it. That is what spreads the spray. Where it comes free the surface pushes it clear
//! of itself if it has to, and the contact pressure it was squeezed at lets go and throws it
//! off along the normal at p / (rho c), the speed a release wave gives.

use crate::AIR;
use crate::collide::Target;
use crate::contact::SLIDING_FRICTION;
use crate::data::MatId;
use crate::debris::{Debris, DebrisKind, scatter};
use crate::geom::V2;
use crate::shell::{Body, Frame};
use crate::sim::Sim;

/// A piece of rubble riding on the leading surface of a body.
#[derive(Clone, Debug)]
pub struct Pushed {
    /// The cell of the body it rides on.
    cell: u32,
    mass: f64,
    temp: f32,
    mat: MatId,
    /// Plate it came from.
    owner: u16,
    /// Where across the cell it sits, in cells (-0.5..0.5).
    off: f64,
    /// Speed it gains as its pressure lets go, m/s.
    release: f64,
}

/// Most particles one pool breaks into.
const MAX_PIECES: usize = 160;

impl Body {
    /// Add cut plate material to the rubble ahead of the nose. Keeps its heat.
    /// `release`: speed it will gain when the pressure it was cut at lets go, m/s.
    pub(crate) fn push_ahead(
        &mut self,
        mass: f64,
        temp: f32,
        mat: MatId,
        owner: u16,
        release: f64,
    ) {
        if mass <= 0.0 {
            return;
        }
        let all = self.pool_mass + mass;
        self.pool_temp =
            ((self.pool_temp as f64 * self.pool_mass + temp as f64 * mass) / all) as f32;
        self.pool_release = (self.pool_release * self.pool_mass + release * mass) / all;
        // The plate's material, not loose rubble picked up on the way.
        if owner > 0 || self.pool_mat == AIR {
            self.pool_mat = mat;
            self.pool_owner = owner;
        }
        self.pool_mass = all;
    }

    /// Forget the rubble (it stays behind in the crater).
    pub(crate) fn drop_rubble(&mut self) {
        self.pool_mass = 0.0;
        self.pool_mat = AIR;
        self.pool_owner = 0;
        self.pushed.clear();
    }

    /// Outline cells with nothing of the body ahead of them along `dir`, with the frontal
    /// area of each, mm^2.
    fn leading_cells(&self, fr: &Frame, dir: V2) -> Vec<(u32, f64)> {
        let ahead = dir * self.cell_mm;
        let lead = |ci: &u32| {
            let w = fr.world(&self.cells[*ci as usize]);
            !self.covers(fr, w + ahead)
        };
        let rim = self.shape.rim.iter().copied();
        rim.filter(lead)
            .map(|ci| (ci, self.cells[ci as usize].area_mm2))
            .collect()
    }
}

impl Sim {
    /// Let go of the rubble ahead of body `si` that is past the rear face of its plate.
    pub(crate) fn release_pushed(&mut self, si: usize) {
        let b = &self.bodies[si];
        if (b.pool_mass <= 0.0 && b.pushed.is_empty()) || b.speed() < 1.0 {
            return;
        }
        let into = -b.contact_normal;
        let heading = b.vel.norm();
        if b.pool_mass > 0.0 {
            let tip = match b.kind {
                crate::shell::BodyKind::Shell => b.nose_world(),
                crate::shell::BodyKind::Chunk => b.com_world() + heading * b.radius(),
            };
            let owner = if b.pool_owner > 0 {
                b.pool_owner
            } else {
                b.contact_owner
            };
            if self.is_behind(owner, tip, into) {
                self.break_up_pool(si, owner, heading);
            }
        }
        if self.bodies[si].pushed.is_empty() {
            return;
        }
        self.bodies[si].fresh_shape();
        let mut held = std::mem::take(&mut self.bodies[si].pushed);
        let b = &self.bodies[si];
        let (fr, top) = (b.frame(), b.top_speed());
        let lead = b.leading_cells(&fr, heading);
        let near: Vec<usize> = (0..self.bodies.len())
            .filter(|&o| {
                let q = &self.bodies[o];
                let reach = q.radius() + b.radius() + 4.0 * self.cell_mm;
                q.alive && !q.exited && (q.com_world() - fr.com).len2() <= reach * reach
            })
            .collect();
        for &o in &near {
            self.bodies[o].fresh_shape();
        }
        let mut out = Vec::new();
        held.retain(|p| match self.way_out(si, &fr, &lead, &near, p, into) {
            Some((at, vel)) => {
                out.push((at, vel, p.clone()));
                false
            }
            None => true,
        });
        self.bodies[si].pushed = held;
        for (at, vel, p) in out {
            let jitter = V2::new(self.rng.normal() as f64, self.rng.normal() as f64) * 5.0;
            let source = top + p.release;
            let vel = scatter(vel, jitter, source);
            let kind = DebrisKind::Spall;
            self.throw(at, vel, source, p.mass as f32, p.mat, p.temp, kind);
        }
    }

    /// A particle that body `o` has moved onto, or that started inside it: out in the open the
    /// surface pushes it out ahead of itself, along the surface's normal. False (and nothing
    /// done) while the body is still boring through a plate there, or if there is no room:
    /// then the particle is ejecta in a tight channel.
    pub(crate) fn pushed_clear(&self, o: &Target, d: &mut Debris) -> bool {
        let b = &self.bodies[o.si];
        let p = V2::new(d.x as f64, d.y as f64);
        if b.in_contact && !self.is_behind(b.contact_owner, p, -b.contact_normal) {
            return false;
        }
        let n = b.outline_normal(&o.frame, p);
        if n == V2::ZERO {
            return false;
        }
        let mut q = p;
        for _ in 0..6 {
            q = q + n * (0.5 * self.cell_mm);
            if self.in_target(o, q.x as f32, q.y as f32) {
                continue;
            }
            let Some((i, j)) = self.grid.cell_at(q.x, q.y) else {
                return false;
            };
            if self.grid.mat[self.grid.idx(i, j)] != AIR {
                return false;
            }
            let v = V2::new(d.vx as f64, d.vy as f64);
            let push = (o.frame.point_vel(p) - v).dot(n).max(0.0);
            let v = v + n * push;
            (d.x, d.y) = (q.x as f32, q.y as f32);
            (d.vx, d.vy) = (v.x as f32, v.y as f32);
            d.source_speed = d.source_speed.max(d.speed());
            return true;
        }
        false
    }

    /// Break the pool into particles of the usual mass, spread over the leading surface by
    /// its frontal area (that is where, and in what share, the rubble was cut).
    pub(crate) fn break_up_pool(&mut self, si: usize, owner: u16, heading: V2) {
        self.bodies[si].fresh_shape();
        let b = &self.bodies[si];
        let lead = b.leading_cells(&b.frame(), heading);
        let area: f64 = lead.iter().map(|l| l.1).sum();
        if area <= 0.0 {
            return;
        }
        let (mass, mat, release) = (b.pool_mass, b.pool_mat, b.pool_release);
        // (Rubble of another metal mixed in can be hotter than this one melts.)
        let temp = b.pool_temp.min(self.prop(mat).melt_k);
        let n = (mass / self.params.debris_mass_kg as f64).ceil() as usize;
        let n = n.clamp(1, MAX_PIECES);
        let mut pieces = Vec::with_capacity(n);
        let (mut next, mut sum) = (0, lead[0].1);
        for q in 0..n {
            let x = (q as f64 + self.rng.f64()) / n as f64 * area;
            while sum < x && next + 1 < lead.len() {
                next += 1;
                sum += lead[next].1;
            }
            pieces.push(Pushed {
                cell: lead[next].0,
                mass: mass / n as f64,
                temp,
                mat,
                owner,
                off: self.rng.f64() - 0.5,
                release,
            });
        }
        let b = &mut self.bodies[si];
        b.pushed.extend(pieces);
        b.pool_mass = 0.0;
        b.pool_mat = AIR;
        b.pool_owner = 0;
    }

    /// Where and how fast piece `p` leaves the nose, if it can: next to its own spot on the
    /// surface, else the nearest free place further out along the nose.
    fn way_out(
        &self,
        si: usize,
        fr: &Frame,
        lead: &[(u32, f64)],
        near: &[usize],
        p: &Pushed,
        into: V2,
    ) -> Option<(V2, V2)> {
        let b = &self.bodies[si];
        let cell = self.cell_mm;
        let free = |q: V2| {
            self.grid
                .cell_at(q.x, q.y)
                .is_some_and(|(i, j)| self.grid.mat[self.grid.idx(i, j)] == AIR)
                && self.is_behind(p.owner, q, into)
                && !near.iter().any(|&o| {
                    let t = &self.bodies[o];
                    t.covers(&if o == si { *fr } else { t.frame() }, q)
                })
        };
        let heading = fr.vel.norm();
        let side = heading.perp();
        let lat = |w: V2| (w - fr.com).dot(side);
        let home = fr.world(&b.cells[p.cell as usize]);
        let from = lat(home);
        let out = if from < 0.0 { -1.0 } else { 1.0 };
        // Its own spot first, then the ones further out on the same flank, nearest first.
        let mut spots: Vec<(f64, V2)> = lead
            .iter()
            .map(|&(ci, _)| fr.world(&b.cells[ci as usize]))
            .map(|w| ((lat(w) - from) * out, w))
            .filter(|s| s.0 > 0.25 * cell)
            .collect();
        spots.sort_by(|x, y| x.0.total_cmp(&y.0));
        spots.insert(0, (0.0, home));
        // What the contact gave it, where it was cut. A contact can only push it along the
        // normal, and drag it along by friction: the nose slides past under the rest.
        let face = |w: V2| {
            let (n, v) = (b.outline_normal(fr, w), fr.point_vel(w));
            (if v.dot(n) > 0.0 { n } else { heading }, v)
        };
        let given = {
            let (n, v) = face(home);
            let push = v.dot(n).max(0.0);
            let along = v - n * push;
            let drag = SLIDING_FRICTION * push / along.len().max(1e-9);
            n * push + along * drag.min(1.0)
        };
        for (_, w) in spots {
            let (n, v) = face(w);
            for k in 1..=4 {
                let q = w + n * (0.5 * cell * k as f64) + n.perp() * (p.off * cell);
                if free(q) {
                    // Where it comes free the surface pushes it clear of itself, if it has to.
                    let clear = (v - given).dot(n).max(0.0);
                    let vel = given + n * (clear + p.release);
                    // It cannot be wedged into the plate it lies behind: pressed against
                    // the rear face, it slides off along it.
                    return Some((q, vel + into * (-vel.dot(into)).max(0.0)));
                }
            }
        }
        None
    }
}
