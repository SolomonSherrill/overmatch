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
use crate::params::fragment_mm;
use crate::shell::{Body, Frame};
use crate::sim::{MatProps, Sim};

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
    /// How far the nose has slid past under it while another plate gripped it, mm.
    slid: f64,
    /// Its size, mm (see `fragment_mm`).
    size: f64,
}

/// A body's leading surface and what is around it, for a step.
struct Nose {
    /// The body, and where it is.
    si: usize,
    fr: Frame,
    /// The way it goes.
    dir: V2,
    lead: Vec<Lead>,
    /// Bodies close enough to be in the way.
    near: Vec<usize>,
    /// Into the plate, from its front.
    into: V2,
}

/// What becomes of a piece of rubble in a step.
enum Fate {
    /// It still rides on the nose.
    Held,
    /// It is free, here and with this velocity.
    Out(V2, V2),
    /// The body has slid past it: it stays in the wall of the hole.
    Left,
}

/// A cell on the leading surface of a body.
struct Lead {
    cell: u32,
    /// Frontal area, mm^2.
    area: f64,
    /// Where it is now.
    at: V2,
    /// Where the strip of surface it stands for is across and along the way the body goes, from
    /// the centre of mass, mm. (Along: not a whole number of cells.)
    across: f64,
    along: f64,
}

/// Outward normal of a leading surface at `across`, as far as something `size` mm long that lies
/// on it there can tell. (Taken from one cell to the next, a step of the outline would say more
/// the finer the cells, and an edge would be rounder the coarser they are.)
fn normal_at(lead: &[Lead], dir: V2, across: f64, size: f64) -> V2 {
    let (Some(first), Some(last)) = (lead.first(), lead.last()) else {
        return dir;
    };
    let along = |x: f64| {
        let q = lead
            .partition_point(|l| l.across < x)
            .clamp(1, lead.len() - 1);
        let (a, b) = (&lead[q - 1], &lead[q]);
        let t = (x - a.across) / (b.across - a.across).max(1e-9);
        a.along + (b.along - a.along) * t.clamp(0.0, 1.0)
    };
    let lo = (across - 0.5 * size).max(first.across);
    let hi = (across + 0.5 * size).min(last.across);
    if hi - lo < 0.25 * size {
        return dir;
    }
    (dir * (hi - lo) - dir.perp() * (along(hi) - along(lo))).norm()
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

    /// The nose cuts plate `owner`, pressing on it this hard, Pa. Rubble of other plates that it
    /// still carries is squeezed no harder than that now: a liner bears less than armor, and that is
    /// all there is left to let go of where the rubble gets out.
    pub(crate) fn ease_pushed(&mut self, owner: u16, pressure: f64, props: &[MatProps]) {
        for p in self.pushed.iter_mut().filter(|p| p.owner != owner) {
            let m = &props[p.mat as usize];
            p.release = p.release.min(pressure / (m.rho as f64 * m.c as f64));
        }
    }

    /// Forget the rubble (it stays behind in the crater).
    pub(crate) fn drop_rubble(&mut self) {
        self.pool_mass = 0.0;
        self.pool_mat = AIR;
        self.pool_owner = 0;
        self.pushed.clear();
    }

    /// The leading surface along `dir`: outline cells with nothing of the body ahead of
    /// them, from one side to the other.
    fn leading_cells(&self, fr: &Frame, dir: V2) -> Vec<Lead> {
        let ahead = dir * self.cell_mm;
        let lead = |ci: &u32| {
            let w = fr.world(&self.cells[*ci as usize]);
            !self.covers(fr, w + ahead)
        };
        let rim = self.shape.rim.iter().copied();
        let mut all: Vec<Lead> = rim
            .filter(lead)
            .map(|ci| {
                let c = &self.cells[ci as usize];
                let at = fr.world(c);
                let face = at + fr.d * self.tips.face(c, self.cell_mm) - fr.com;
                Lead {
                    cell: ci,
                    area: c.area_mm2,
                    at,
                    across: (at - fr.com).dot(dir.perp()),
                    along: face.dot(dir),
                }
            })
            .collect();
        all.sort_by(|x, y| x.across.total_cmp(&y.across).then(x.cell.cmp(&y.cell)));
        // One cell a strip: the foremost. (Where a step of the outline is longer than a cell,
        // or a gap has worn into it, another cell of the same strip lies open behind it.)
        all.dedup_by(|y, x| {
            let same = y.across - x.across < 0.5 * self.cell_mm;
            if same && y.along > x.along {
                std::mem::swap(x, y);
            }
            same
        });
        all
    }
}

impl Sim {
    /// Let go of the rubble ahead of body `si` that is past the rear face of its plate.
    /// `dt`: length of the step, s.
    pub(crate) fn release_pushed(&mut self, si: usize, dt: f64) {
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
        let nose = Nose {
            si,
            fr,
            dir: heading,
            lead,
            near,
            into,
        };
        // Which strips of the surface have an opening, for rubble of each plate.
        let largest = held.iter().map(|p| p.size).fold(0.0, f64::max);
        let mut owners: Vec<u16> = held.iter().map(|p| p.owner).collect();
        owners.dedup();
        owners.sort_unstable();
        owners.dedup();
        let open: Vec<Vec<bool>> = owners
            .iter()
            .map(|&o| {
                let open = |l: &Lead| {
                    let n = normal_at(&nose.lead, heading, l.across, largest);
                    self.opening(&nose, o, l.at, n, 0.0, largest)
                };
                nose.lead.iter().map(|l| open(l).is_some()).collect()
            })
            .collect();
        let mut out = Vec::new();
        held.retain_mut(|p| {
            let open = &open[owners.binary_search(&p.owner).expect("listed")];
            match self.way_out(&nose, open, p, dt) {
                Fate::Out(at, vel) => {
                    out.push((at, vel, p.clone()));
                    false
                }
                Fate::Held => true,
                Fate::Left => false,
            }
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
    /// then the particle is ejecta in a tight channel. Where it was touched, and the impulse
    /// the particle got, N s: the body gets as much back there (see `step_debris`), or a body
    /// sweeping through particles would make momentum.
    pub(crate) fn pushed_clear(&self, o: &Target, d: &mut Debris) -> Option<(V2, V2)> {
        let b = &self.bodies[o.si];
        let p = V2::new(d.x as f64, d.y as f64);
        if b.in_contact && !self.is_behind(b.contact_owner, p, -b.contact_normal) {
            return None;
        }
        let n = b.outline_normal(&o.frame, p);
        if n == V2::ZERO {
            return None;
        }
        let mut q = p;
        for _ in 0..6 {
            q = q + n * (0.5 * self.cell_mm);
            if self.in_target(o, q.x as f32, q.y as f32) {
                continue;
            }
            let (i, j) = self.grid.cell_at(q.x, q.y)?;
            if self.grid.mat[self.grid.idx(i, j)] != AIR {
                return None;
            }
            let v = V2::new(d.vx as f64, d.vy as f64);
            let push = (o.frame.point_vel(p) - v).dot(n).max(0.0);
            // (An inelastic touch between the two, the body turning about its centre: a light
            // piece is pushed back as much as the particle is pushed on, not more.)
            let rn = ((p - b.com_world()) * 1e-3).cross(n);
            let give = 1.0 / d.mass as f64 + 1.0 / b.mass + rn * rn / b.inertia;
            let j = push / give;
            let v = v + n * (j / d.mass as f64);
            (d.x, d.y) = (q.x as f32, q.y as f32);
            (d.vx, d.vy) = (v.x as f32, v.y as f32);
            d.source_speed = d.source_speed.max(d.speed());
            return Some((p, n * j));
        }
        None
    }

    /// Break the pool into particles of the usual mass, spread over the leading surface by
    /// its frontal area (that is where, and in what share, the rubble was cut).
    pub(crate) fn break_up_pool(&mut self, si: usize, owner: u16, heading: V2) {
        self.bodies[si].fresh_shape();
        let b = &self.bodies[si];
        let lead = b.leading_cells(&b.frame(), heading);
        let area: f64 = lead.iter().map(|l| l.area).sum();
        if area <= 0.0 {
            return;
        }
        let (mass, mat, release) = (b.pool_mass, b.pool_mat, b.pool_release);
        // (Rubble of another metal mixed in can be hotter than this one melts.)
        let temp = b.pool_temp.min(self.prop(mat).melt_k);
        let n = (mass / self.params.debris_mass_kg as f64).ceil() as usize;
        let n = n.clamp(1, MAX_PIECES);
        let mut pieces = Vec::with_capacity(n);
        let (mut next, mut sum) = (0, lead[0].area);
        for q in 0..n {
            let x = (q as f64 + self.rng.f64()) / n as f64 * area;
            while sum < x && next + 1 < lead.len() {
                next += 1;
                sum += lead[next].area;
            }
            pieces.push(Pushed {
                cell: lead[next].cell,
                mass: mass / n as f64,
                temp,
                mat,
                owner,
                off: self.rng.f64() - 0.5,
                release,
                slid: 0.0,
                size: fragment_mm(mass / n as f64, self.prop(mat).rho as f64),
            });
        }
        let b = &mut self.bodies[si];
        b.pushed.extend(pieces);
        b.pool_mass = 0.0;
        b.pool_mat = AIR;
        b.pool_owner = 0;
    }

    /// The first place off spot `w` of the nose, along its normal `n`, with room for a piece
    /// `size` mm long that came out of plate `owner`. `off`: how far to the side, mm.
    fn opening(&self, at: &Nose, owner: u16, w: V2, n: V2, off: f64, size: f64) -> Option<V2> {
        let half = 0.5 * self.cell_mm;
        let other = |q: V2| {
            let mut others = at.near.iter().filter(|&&o| o != at.si);
            others.any(|&o| self.bodies[o].covers(&self.bodies[o].frame(), q))
        };
        let free = |q: V2| {
            self.grid
                .cell_at(q.x, q.y)
                .is_some_and(|(i, j)| self.grid.mat[self.grid.idx(i, j)] == AIR)
                && self.is_behind(owner, q, at.into)
                && !self.bodies[at.si].covers(&at.fr, q)
                && !other(q)
        };
        let steps = (size / half).ceil() as i32;
        // (With a plug riding ahead of the nose there is no way out through it, even if there
        // is room on its far side.)
        (1..=4)
            .map(|k| w + n * (half * k as f64) + n.perp() * off)
            .take_while(|&q| !other(q))
            .find(|&q| (0..=steps).all(|m| free(q + n * (half * m as f64))))
    }

    /// Where and how fast piece `p` leaves the nose, if it can: next to its own spot on the
    /// surface, else the nearest free place further out along the nose. It needs an opening of
    /// its own size: the slit the nose cuts ahead of itself in a liner is no way out.
    /// `open`: which of the leading cells have one.
    fn way_out(&self, at: &Nose, open: &[bool], p: &mut Pushed, dt: f64) -> Fate {
        let (b, fr, lead, into) = (&self.bodies[at.si], &at.fr, &at.lead, at.into);
        let cell = self.cell_mm;
        let heading = at.dir;
        let home = fr.world(&b.cells[p.cell as usize]);
        let from = (home - fr.com).dot(heading.perp());
        let out = if from < 0.0 { -1.0 } else { 1.0 };
        let strip = lead.iter().position(|l| l.cell == p.cell);
        let own = match strip {
            Some(_) => normal_at(lead, heading, from + p.off * cell, p.size),
            None => b.outline_normal(fr, home),
        };
        // What the contact gave it, where it was cut. A contact can only push it along the
        // normal, and drag it along by friction: the nose slides past under the rest.
        let face = |w: V2, n: V2| {
            let v = fr.point_vel(w);
            (if v.dot(n) > 0.0 { n } else { heading }, v)
        };
        let given = {
            let (n, v) = face(home, own);
            let push = v.dot(n).max(0.0);
            let along = v - n * push;
            let drag = SLIDING_FRICTION * push / along.len().max(1e-9);
            n * push + along * drag.min(1.0)
        };
        // Its own spot first, then the nearest one further out on the same flank.
        let try_at = |w: V2, n: V2| {
            let (n, v) = face(w, n);
            let q = self.opening(at, p.owner, w, n, p.off * cell, p.size)?;
            // Where it comes free the surface pushes it clear of itself, if it has to.
            let clear = (v - given).dot(n).max(0.0);
            let vel = given + n * (clear + p.release);
            // It cannot be wedged into the plate it lies behind: pressed against the rear
            // face, it slides off along it.
            Some(Fate::Out(q, vel + into * (-vel.dot(into)).max(0.0)))
        };
        if strip.is_none_or(|q| open[q])
            && let Some(way) = try_at(home, own)
        {
            return way;
        }
        let mut further: Vec<(f64, &Lead)> = lead
            .iter()
            .zip(open)
            .filter(|(_, open)| **open)
            .map(|(l, _)| ((l.across - from) * out, l))
            .filter(|s| s.0 > 0.25 * cell)
            .collect();
        further.sort_by(|x, y| x.0.total_cmp(&y.0));
        if let Some(way) = further
            .iter()
            .find_map(|(_, l)| try_at(l.at, normal_at(lead, heading, l.across, p.size)))
        {
            return way;
        }
        // No way out. Next to another plate (a liner) it is squeezed between the nose and the
        // wall, and the wall grips it. Rubble ahead of the blunt front is pushed on all the
        // same; off the slanting sides the nose slides past under it. Once the nose has done
        // that for half its length, more of the piece is in the wall than on the nose.
        let beside = home + own * (0.5 * (cell + p.size));
        let gripped = self.grid.cell_at(beside.x, beside.y).is_some_and(|(i, j)| {
            let k = self.grid.idx(i, j);
            self.grid.mat[k] != AIR && self.grid.owner[k] != p.owner
        });
        if gripped && self.is_behind(p.owner, home, into) {
            p.slid += (fr.vel - given).len() * dt * 1e3;
        }
        if p.slid > 0.5 * p.size {
            Fate::Left
        } else {
            Fate::Held
        }
    }
}
