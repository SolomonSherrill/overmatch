//! The front of a shell as a surface: which way it pushes, and when.
//!
//! The grid holds a slice through the middle of a round shell. Each lateral strip of the slice
//! stands for everything of the shell at that place across, in front of and behind the slice
//! too. Out there a pointed nose lies further back, so that part meets the plate later than the
//! strip's own cell does, by the distance it lies back, and pushes at a place that much further
//! back. Without this a nose that touches a slanting plate at its tip is thrown aside by the
//! force of its full width.

use crate::geom::V2;
use crate::shell::Body;

/// Over how much of the nose its direction is taken, mm. A distance and not a number of cells,
/// so that a coarse nose points the same way as a fine one.
const FACET_MM: f64 = 16.0;
/// Parts each half of a strip's width is divided into.
const PARTS: usize = 5;
/// Length of one entry of the force's history, mm of travel.
const BIN_MM: f64 = 1.0;
/// A body that hardly moves counts as moving this fast, m/s: what is left of the push fades.
const CREEP_M_S: f64 = 5.0;

/// The foremost cell of a lateral strip.
#[derive(Clone, Copy)]
struct Strip {
    /// Across and along the axis, to the surface, mm.
    b: f64,
    a: f64,
    kb: i32,
    penetrator: bool,
}

/// Where the front of each lateral strip of a body is, from one side to the other.
#[derive(Default)]
pub(crate) struct Outline(Vec<Strip>);

impl Outline {
    pub(crate) fn of(body: &Body) -> Self {
        let e = &body.extent;
        let mut strips: Vec<Option<Strip>> = vec![None; e.front.len()];
        for &ci in &body.surface {
            let c = &body.cells[ci as usize];
            let q = (c.kb - e.kb_min) as usize;
            if c.alive && c.a >= e.front[q] - 1e-9 {
                strips[q] = Some(Strip {
                    b: c.b,
                    a: c.a + body.tips.face(c, body.cell_mm),
                    kb: c.kb,
                    // (A cap pushes on the nose it sits on.)
                    penetrator: c.penetrator || body.is_cap(c),
                });
            }
        }
        let mut strips: Vec<Strip> = strips.into_iter().flatten().collect();
        strips.sort_by(|p, q| p.b.total_cmp(&q.b));
        Outline(strips)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Place of the surface along the axis at `b` across it (beyond the sides: as at them).
    fn at(&self, b: f64) -> f64 {
        let line = &self.0;
        let i = line.partition_point(|p| p.b < b);
        if i == 0 {
            return line[0].a;
        }
        let Some(q) = line.get(i) else {
            return line[i - 1].a;
        };
        let p = line[i - 1];
        p.a + (q.a - p.a) * (b - p.b) / (q.b - p.b)
    }

    /// Outward normal of the surface at `b`: its parts along the axis and across it.
    pub(crate) fn normal(&self, b: f64) -> (f64, f64) {
        let line = &self.0;
        let lo = (b - 0.5 * FACET_MM).max(line[0].b);
        let hi = (b + 0.5 * FACET_MM).min(line[line.len() - 1].b);
        if hi - lo < 1e-6 {
            return (1.0, 0.0);
        }
        let slope = (self.at(hi) - self.at(lo)) / (hi - lo);
        let l = (1.0 + slope * slope).sqrt();
        (1.0 / l, -slope / l)
    }

    /// Place along the axis of the surface of the round body at `r` from the axis.
    fn round_at(&self, r: f64) -> f64 {
        0.5 * (self.at(r) + self.at(-r))
    }
}

/// Force on a strip (along the axis, across it), N, and the plate it comes from.
#[derive(Clone, Copy, Debug, Default)]
struct Push {
    force: [f32; 2],
    owner: u16,
}

/// What the plate has pushed on each strip of a nose with, over the last stretch of its way:
/// the parts of the strip that lie further back meet it only now.
#[derive(Clone, Debug, Default)]
pub struct NoseLoad {
    /// By strip and place on the way, as a ring. Empty while nothing is still to come.
    force: Vec<Push>,
    bins: usize,
    /// How far the body has come, mm, and how far it had when it last touched the plate.
    way: f64,
    touched: f64,
}

/// The push on a nose in one step.
#[derive(Default)]
pub(crate) struct NosePush {
    /// N, in the world.
    pub force: V2,
    /// About the centre of mass, N m.
    pub torque: f64,
    /// Bending moment about the centre of mass from the loads across the penetrator, N m.
    pub bend: f64,
    /// The force by the plate it comes from.
    pub from: Vec<(u16, V2)>,
}

impl NosePush {
    /// Add a force that plate `owner` pushes on the nose with.
    pub(crate) fn add(&mut self, owner: u16, force: V2) {
        match self.from.iter_mut().find(|f| f.0 == owner) {
            Some(f) => f.1 = f.1 + force,
            None => self.from.push((owner, force)),
        }
    }
}

impl NoseLoad {
    pub(crate) fn pending(&self) -> bool {
        !self.force.is_empty()
    }
}

impl Body {
    /// Take up the force on each strip of the nose in this step (`now`: strip, plate, and the
    /// force along the axis and across it) and give what its whole width is pushed with.
    pub(crate) fn push_on_nose(
        &mut self,
        outline: &Outline,
        now: &[(i32, u16, V2)],
        dt: f64,
    ) -> NosePush {
        let mut push = NosePush::default();
        let (axis, side, com, cell) = (self.dir(), self.dir().perp(), self.com, self.cell_mm);
        let load = &mut self.nose_load;
        // Going backwards it leaves the plate with its whole width at once.
        if self.vel.dot(axis) < 0.0 || (now.is_empty() && !load.pending()) {
            *load = NoseLoad::default();
            return push;
        }
        let strips = self
            .cells
            .iter()
            .map(|c| c.kb + 1)
            .max()
            .unwrap_or(0)
            .max(0) as usize;
        let line = &outline.0;
        if !load.pending() {
            let (lo, hi) = line.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| {
                (lo.min(p.a), hi.max(p.a))
            });
            load.bins = ((hi - lo) / BIN_MM).ceil() as usize + 2;
            load.force = vec![Push::default(); strips * load.bins];
            load.way = load.bins as f64 * BIN_MM;
        }
        let bins = load.bins;
        let bin = |way: f64| (way / BIN_MM) as usize;
        let was = bin(load.way);
        load.way += self.vel.len().max(CREEP_M_S) * dt * 1e3;
        let is = bin(load.way);
        for x in if is > was { was + 1 } else { is }..=is {
            for q in 0..strips {
                load.force[q * bins + x % bins] = Push::default();
            }
            for &(kb, owner, f) in now {
                let e = &mut load.force[kb as usize * bins + x % bins];
                e.force = [e.force[0] + f.x as f32, e.force[1] + f.y as f32];
                e.owner = owner;
            }
        }
        if !now.is_empty() {
            load.touched = load.way;
        }
        // (A core's strips are as wide as the core, not as the carrier round it.)
        let radius = |pen: bool| {
            let strips = line.iter().filter(|p| p.penetrator || !pen);
            strips.map(|p| p.b.abs()).fold(0.0, f64::max) + 0.5 * cell
        };
        let radius = [radius(false), radius(true)];
        for p in line {
            let r = radius[p.penetrator as usize];
            let half = (r * r - p.b * p.b).max(0.0).sqrt();
            let here = outline.round_at(p.b.abs());
            for z in 0..PARTS {
                let z = (z as f64 + 0.5) / PARTS as f64 * half;
                let back = here - outline.round_at((p.b * p.b + z * z).sqrt());
                let back = back.clamp(0.0, (bins - 1) as f64 * BIN_MM);
                let f = load.force[p.kb as usize * bins + bin(load.way - back) % bins];
                if f.force == [0.0; 2] {
                    continue;
                }
                let owner = f.owner;
                let f = V2::new(f.force[0] as f64, f.force[1] as f64) * (1.0 / PARTS as f64);
                let force = axis * f.x + side * f.y;
                push.force = push.force + force;
                push.add(owner, force);
                let lever = (V2::new(p.a - back, p.b) - com) * 1e-3;
                push.torque += lever.cross(f);
                // (A carrier only holds its core by a press fit, and crushes or lets go long
                // before it could pass on a load that bends the core.)
                if p.penetrator {
                    push.bend += lever.x * f.y;
                }
            }
        }
        if load.way - load.touched > bins as f64 * BIN_MM {
            *load = NoseLoad::default();
        }
        push
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::GameData;
    use crate::shell::Body;

    fn ap(cell_mm: f64) -> Body {
        let data = GameData::embedded();
        let def = data.shell("ap").unwrap();
        Body::new(def, &data, cell_mm, V2::ZERO, V2::new(500.0, 0.0), 0.0)
    }

    /// Whatever pushes on the strips arrives in full once the widest part has passed, and
    /// nothing is left after that.
    #[test]
    fn all_of_a_push_arrives() {
        for cell in [2.0, 4.0, 8.0] {
            let mut b = ap(cell);
            let outline = Outline::of(&b);
            let one = |p: &Strip| (p.kb, 1, V2::new(-1.0, 0.0));
            let now: Vec<(i32, u16, V2)> = outline.0.iter().map(one).collect();
            let full = now.len() as f64;
            let dt = 0.2e-6;
            let (mut given, mut got) = (0.0, 0.0);
            let first = b.push_on_nose(&outline, &now, dt).force.len();
            assert!(first < 0.5 * full, "{cell} mm: {first} of {full} at once");
            for n in 1..8000 {
                let touching = n < 2000;
                let f = b.push_on_nose(&outline, if touching { &now } else { &[] }, dt);
                given += if touching { full } else { 0.0 };
                got += f.force.len();
            }
            assert!(
                (got / given - 1.0).abs() < 0.02,
                "{cell} mm: {got} of {given}"
            );
            assert!(!b.nose_load.pending());
        }
    }
}
