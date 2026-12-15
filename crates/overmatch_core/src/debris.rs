//! Debris particles: broken plate cells, shell fragments and crater ejecta.

use crate::data::MatId;
use crate::geom::V2;
use crate::sim::Sim;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebrisKind {
    /// Spall or broken cells from a plate.
    Spall,
    /// Material splashing back out of the crater.
    Ejecta,
    /// Pieces of the shell.
    ShellFragment,
}

#[derive(Clone, Debug)]
pub struct Debris {
    /// Unique per shot (spawn order).
    pub id: u32,
    /// Position, mm.
    pub x: f32,
    pub y: f32,
    /// Velocity, m/s.
    pub vx: f32,
    pub vy: f32,
    /// 3D mass, kg.
    pub mass: f32,
    pub mat: MatId,
    pub temp: f32,
    pub kind: DebrisKind,
    pub alive: bool,
    /// Came to rest (still drawn, no longer moves).
    pub resting: bool,
    /// Distance from spawn at which it leaves the 2D slice, mm.
    pub leave_dist: f32,
    pub ox: f32,
    pub oy: f32,
    /// Left the slice (3D spread): drawn fading out; still collides with cells, but
    /// will not hit anything outside the plates (crew) and never settles.
    pub out_of_slice: bool,
    /// 1 = fully visible.
    pub fade: f32,
    pub age: f32,
}

impl Debris {
    pub fn speed(&self) -> f32 {
        (self.vx * self.vx + self.vy * self.vy).sqrt()
    }
}

/// Broken-off material waiting to be thrown as one particle.
#[derive(Clone, Debug)]
pub struct Shed {
    kind: DebrisKind,
    mat: MatId,
    /// Grid chunk it came from: only neighbouring bits share a particle.
    chunk: usize,
    mass: f32,
    /// Mass-weighted temperature sum, kg K.
    heat: f32,
    pos: V2,
    vel: V2,
    since: f64,
}

/// Bits that do not add up to a full particle within this time leave as a lighter one, s.
const SHED_WAIT_S: f64 = 10e-6;

impl Sim {
    /// Throw off a bit of broken material. Bits lighter than the usual particle mass
    /// collect with others from the same place until they make a full particle, so the
    /// number of particles depends on the mass broken, not on the cell size. The particle
    /// has their summed mass and heat, the place of the latest bit, and the velocity of
    /// one of them (drawn by mass): on average that keeps momentum, energy and the
    /// spread of directions, where averaging would narrow the spray.
    pub(crate) fn shed(
        &mut self,
        pos: V2,
        vel: V2,
        mass: f32,
        mat: MatId,
        temp: f32,
        kind: DebrisKind,
    ) {
        if mass <= 0.0 {
            return; // melted away completely: its mass left as droplets
        }
        let full = self.params.debris_mass_kg;
        if mass >= full {
            self.spawn_debris(pos, vel, mass, mat, temp, kind);
            return;
        }
        let Some((i, j)) = self.grid.cell_at(pos.x, pos.y) else {
            return;
        };
        let chunk = self.grid.chunk_of(i, j);
        let found = self
            .shed
            .iter()
            .position(|s| s.kind == kind && s.mat == mat && s.chunk == chunk);
        let Some(n) = found else {
            self.shed.push(Shed {
                kind,
                mat,
                chunk,
                mass,
                heat: mass * temp,
                pos,
                vel,
                since: self.time,
            });
            return;
        };
        let pick = self.rng.f32();
        let s = &mut self.shed[n];
        s.mass += mass;
        s.heat += mass * temp;
        s.pos = pos;
        if pick * s.mass < mass {
            s.vel = vel;
        }
        if s.mass >= full {
            let s = self.shed.remove(n);
            self.spawn_debris(s.pos, s.vel, s.mass, s.mat, s.heat / s.mass, s.kind);
        }
    }

    /// Throw the leftovers that have waited long enough (or all of them).
    pub(crate) fn throw_shed(&mut self, all: bool) {
        let now = self.time;
        let mut n = 0;
        while n < self.shed.len() {
            if all || now - self.shed[n].since > SHED_WAIT_S {
                let s = self.shed.remove(n);
                self.spawn_debris(s.pos, s.vel, s.mass, s.mat, s.heat / s.mass, s.kind);
            } else {
                n += 1;
            }
        }
    }
}
