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
    /// A particle of the jet of a shaped charge (see `jet`).
    Jet,
    /// Filler a squash head has squashed onto armor, waiting for its fuze. Never a particle of the
    /// sim: recordings show the pad with it.
    Pad,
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
    /// Mass, kg.
    pub mass: f32,
    pub mat: MatId,
    pub temp: f32,
    pub kind: DebrisKind,
    pub alive: bool,
    /// Came to rest (still drawn, no longer moves).
    pub resting: bool,
    /// Where it started.
    pub ox: f32,
    pub oy: f32,
    pub age: f32,
    /// Speed of the fastest thing that had a part in throwing it, m/s (see `throw`).
    pub source_speed: f32,
    /// Where it is in a dummy it is passing through.
    pub passage: crate::dummy::Passage,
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
    /// Fastest source of any of the bits, m/s.
    source: f64,
    since: f64,
}

/// `vel` scattered by `jitter`. Breaking up turns the pieces' paths aside but gives them no
/// energy: the result is never faster than `most`.
pub(crate) fn scatter(vel: V2, jitter: V2, most: f64) -> V2 {
    let v = vel + jitter;
    let sp = v.len();
    if sp > most { v * (most / sp) } else { v }
}

/// Bits that do not add up to a full particle within this time leave as a lighter one, s.
const SHED_WAIT_S: f64 = 10e-6;

impl Sim {
    /// Throw off a bit of broken material. Bits lighter than the usual particle mass
    /// collect with others from the same place until they make a full particle, so the
    /// number of particles depends on the mass broken, not on the cell size. The particle
    /// has their summed mass, heat and momentum, and the place of the latest bit. (Bits
    /// collect only within one chunk, so the spray narrows little.) `source`: see `throw`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn shed(
        &mut self,
        pos: V2,
        vel: V2,
        source: f64,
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
            self.throw(pos, vel, source, mass, mat, temp, kind);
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
                source,
                since: self.time,
            });
            return;
        };
        let s = &mut self.shed[n];
        // (Their momentum together: taking one bit's velocity, drawn by mass, kept the spread of
        // the spray but made momentum and energy whenever a fast bit was drawn.)
        s.vel = (s.vel * s.mass as f64 + vel * mass as f64) * (1.0 / (s.mass + mass) as f64);
        s.mass += mass;
        s.heat += mass * temp;
        s.pos = pos;
        s.source = s.source.max(source);
        if s.mass >= full {
            let s = self.shed.remove(n);
            self.throw(
                s.pos,
                s.vel,
                s.source,
                s.mass,
                s.mat,
                s.heat / s.mass,
                s.kind,
            );
        }
    }

    /// Throw the leftovers that have waited long enough (or all of them).
    pub(crate) fn throw_shed(&mut self, all: bool) {
        let now = self.time;
        let mut n = 0;
        while n < self.shed.len() {
            if all || now - self.shed[n].since > SHED_WAIT_S {
                let s = self.shed.remove(n);
                self.throw(
                    s.pos,
                    s.vel,
                    s.source,
                    s.mass,
                    s.mat,
                    s.heat / s.mass,
                    s.kind,
                );
            } else {
                n += 1;
            }
        }
    }
}
