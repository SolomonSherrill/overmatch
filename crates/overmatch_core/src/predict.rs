//! What would come of a shot if it were fired now: the real sim, run from a copy of the world
//! as it is, several times, each a little different. A run ends as soon as the outcome is
//! decided.
//!
//! Nothing here touches the world it is asked about.

use crate::data::MaterialCategory;
use crate::geom::V2;
use crate::hash::Fnv;
use crate::outcome::Outcome;
use crate::rng::SimRng;
use crate::sim::{FireCommand, Sim};
use serde::{Deserialize, Serialize};

/// How many runs there are and how far they are from each other (prediction.ron).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spread {
    pub runs: u32,
    /// The point hit, along the face, mm; the shell's yaw, degrees; the strength of what it hits,
    /// as a share. All to either side.
    pub aim_mm: f64,
    pub yaw_deg: f64,
    pub strength: f64,
}

/// What came of the runs so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Odds {
    pub penetrated: u32,
    pub ricochet: u32,
    /// Or broken up.
    pub stopped: u32,
    /// Nothing was hit.
    pub missed: u32,
}

impl Odds {
    pub fn add(&mut self, outcome: Outcome) {
        *match outcome {
            Outcome::Penetrated => &mut self.penetrated,
            Outcome::Ricochet => &mut self.ricochet,
            Outcome::Stopped | Outcome::Shattered => &mut self.stopped,
            Outcome::Miss => &mut self.missed,
        } += 1;
    }

    pub fn runs(&self) -> u32 {
        self.penetrated + self.ricochet + self.stopped + self.missed
    }

    /// One of the counts as a share of all runs.
    pub fn share(&self, count: u32) -> f64 {
        count as f64 / self.runs().max(1) as f64
    }
}

/// Steps after which a run counts as stopped. (As many as `scenario::finish` takes at most; no
/// shot is known to come near it.)
const MOST_STEPS: usize = 4_000_000;

/// One of the runs, under way.
pub struct Attempt {
    sim: Sim,
    steps: usize,
}

impl Attempt {
    /// Run `n` of a prediction. The same world, shot, seed and number always give the same run.
    pub fn new(world: &Sim, shot: &FireCommand, seed: u64, n: u32) -> Self {
        let mut h = Fnv::default();
        h.u64(seed);
        h.u64(n as u64);
        let mut rng = SimRng::new(h.finish());
        let spread = &world.data.prediction;
        let mut within = |most: f64| (2.0 * rng.f64() - 1.0) * most;
        let along = within(spread.aim_mm);
        let yaw = within(spread.yaw_deg);
        let strength = 1.0 + within(spread.strength);
        let mut sim = world.clone();
        sim.rng = SimRng::new(rng.u64());
        sim.scale_strength(strength as f32);
        sim.fire(&FireCommand {
            pos_mm: shot.pos_mm + world.along_the_face(shot) * along,
            yaw_deg: shot.yaw_deg + yaw,
            ..shot.clone()
        });
        Attempt { sim, steps: 0 }
    }

    /// Take up to `steps` steps. The outcome, once it is decided.
    pub fn advance(&mut self, steps: usize) -> Option<Outcome> {
        // (There is no such shell.)
        if !self.sim.bodies.iter().any(|b| b.primary) {
            return Some(Outcome::Miss);
        }
        for _ in 0..steps {
            self.sim.step();
            self.steps += 1;
            if self.steps >= MOST_STEPS && self.sim.report.outcome.is_none() {
                return Some(Outcome::Stopped);
            }
            if self.sim.report.outcome.is_some() {
                break;
            }
        }
        self.sim.report.outcome
    }
}

/// The odds of `shot` at `world` (at its resolution) from `runs` runs, one after the other.
pub fn predict(world: &Sim, shot: &FireCommand, seed: u64, runs: u32) -> Odds {
    let mut odds = Odds::default();
    for n in 0..runs {
        let mut run = Attempt::new(world, shot, seed, n);
        let outcome = loop {
            if let Some(o) = run.advance(1024) {
                break o;
            }
        };
        odds.add(outcome);
    }
    odds
}

impl Sim {
    /// Make everything that can be hit (but people) so much stronger.
    fn scale_strength(&mut self, f: f32) {
        use MaterialCategory::{Projectile, Tissue};
        // (Most of the sim goes by the properties, but a plug's edge by the data.)
        let materials = self.data.materials.iter_mut();
        for (p, m) in self.props.iter_mut().skip(1).zip(materials) {
            if !matches!(m.category, Projectile | Tissue) {
                m.yield_mpa *= f;
                m.uts_mpa *= f;
                p.resist_pa *= f;
                p.yield_pa *= f;
                p.uts_pa *= f;
                p.spall_mpa *= f;
            }
        }
    }

    /// How far to move the start of a shot for it to hit 1 mm further along the face it is aimed
    /// at. (As that was built: what is left of it may face anywhere.)
    fn along_the_face(&self, shot: &FireCommand) -> V2 {
        let dir = shot.vel.norm();
        let side = V2::new(-dir.y, dir.x);
        let far = |off: f64| {
            let from = shot.pos_mm + side * off;
            let shapes = self.shapes.iter().chain(self.tank_shapes.iter().flatten());
            let hits = shapes
                .enumerate()
                .filter_map(|(i, s)| Some((i, s.ray_hit(from, dir)?)));
            hits.min_by(|a, b| a.1.total_cmp(&b.1))
        };
        // (Two things side by side make no slope.)
        let rise = match (far(-0.5), far(0.5)) {
            (Some((i, a)), Some((k, b))) if i == k => b - a,
            _ => 0.0,
        };
        side * (1.0 / (1.0 + rise * rise).sqrt())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::ScenarioSpec;
    use crate::{GameData, Resolution, SimParams};

    /// The runs spread along the face: for a slope that is less across the shot's path.
    #[test]
    fn runs_spread_along_the_face() {
        let data = GameData::embedded();
        for angle in [0.0f64, 45.0, -60.0] {
            let res = Resolution { cell_mm: 8.0 };
            let spec = ScenarioSpec::single_plate(res, "rha", 40.0, angle, "ap", 760.0);
            let world = Sim::new(&data, SimParams::default(), &spec.setup, 1);
            let across = world.along_the_face(&spec.fire_command()).len();
            let cos = angle.to_radians().cos();
            assert!((across - cos).abs() < 1e-6, "{angle}: {across} for {cos}");
        }
        // Right at the edge of something that stands in front of it.
        let res = Resolution { cell_mm: 8.0 };
        let mut spec = ScenarioSpec::single_plate(res, "rha", 40.0, 0.0, "ap", 760.0);
        let shot = spec.fire_command();
        let mut front = spec.setup.plates[0].clone();
        front.center.x -= 20.0;
        front.center.y = shot.pos_mm.y + 0.5 * front.height_mm;
        spec.setup.plates.push(front);
        let world = Sim::new(&data, SimParams::default(), &spec.setup, 1);
        assert!((world.along_the_face(&shot).len() - 1.0).abs() < 1e-6);
    }

    /// A weaker world is weaker in all that resists.
    #[test]
    fn strength_goes_for_everything_that_resists() {
        let data = GameData::embedded();
        let res = Resolution { cell_mm: 8.0 };
        let spec = ScenarioSpec::single_plate(res, "rha", 40.0, 0.0, "ap", 760.0);
        let world = Sim::new(&data, SimParams::default(), &spec.setup, 1);
        let mut weak = world.clone();
        weak.scale_strength(0.5);
        let half = |id: &str| {
            let m = data.material_id(id).unwrap();
            let (a, b) = (weak.prop(m), world.prop(m));
            let (c, d) = (weak.data.mat(m), world.data.mat(m));
            let pairs = [
                (a.resist_pa, b.resist_pa),
                (a.yield_pa, b.yield_pa),
                (a.uts_pa, b.uts_pa),
                (a.spall_mpa, b.spall_mpa),
                (c.yield_mpa, d.yield_mpa),
                (c.uts_mpa, d.uts_mpa),
            ];
            pairs.map(|(a, b)| a / b)
        };
        assert_eq!(half("rha"), [0.5; 6]);
        assert_eq!(half("flesh"), [1.0; 6]);
    }
}
