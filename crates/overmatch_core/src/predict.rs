//! What would come of a shot if it were fired now: the real sim, run from a copy of the world
//! as it is, several times, each a little different. A run ends as soon as the outcome is
//! decided.
//!
//! Nothing here touches the world it is asked about.

use crate::attack::{Objective, Rules};
use crate::data::MaterialCategory;
use crate::geom::V2;
use crate::gun::{dispersed, spread_draw};
use crate::hash::Fnv;
use crate::outcome::Outcome;
use crate::rng::SimRng;
use crate::session::Session;
use crate::sim::{FireCommand, Sim, SimPhase};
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
    /// How long a run goes on once its outcome is decided if there is something to win, s.
    pub after_s: f64,
    /// While something burns, a run goes on for up to this long after the outcome, s of sim time.
    pub burning_s: f64,
    /// How far a gun's shots spread, as an angle (radius), mrad. Where dispersion is on, the
    /// runs spread the same way across the path instead of by `aim_mm` along the face.
    pub dispersion_mrad: f64,
}

/// What there is to win with the shot: a level of attacker mode.
#[derive(Clone, Debug, PartialEq)]
pub struct Goal {
    pub objective: Objective,
    pub rules: Rules,
}

/// What came of one run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fate {
    pub outcome: Outcome,
    /// The goal was reached.
    pub won: bool,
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
    /// Those of all these that reached the goal.
    pub won: u32,
}

impl Odds {
    pub fn add(&mut self, fate: Fate) {
        self.won += fate.won as u32;
        *match fate.outcome {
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
    goal: Option<Goal>,
    /// When to look whether the goal is reached, and when to leave it at that, s of sim time.
    /// Set once the outcome is decided.
    look: f64,
    end: Option<f64>,
}

/// How often to look at that, s. (It counts every cell of every module.)
const LOOK_S: f64 = 1e-3;

impl Attempt {
    /// Run `n` of a prediction. The same world, shot, seed and number always give the same run.
    pub fn new(world: &Sim, shot: &FireCommand, seed: u64, n: u32) -> Self {
        Self::spread(world, shot, seed, n, None)
    }

    /// The same where shots spread `dispersion` mm (radius) to either side of the aim: the run
    /// goes where shot dispersion might take it.
    pub fn spread(
        world: &Sim,
        shot: &FireCommand,
        seed: u64,
        n: u32,
        dispersion: Option<f64>,
    ) -> Self {
        let mut h = Fnv::default();
        h.u64(seed);
        h.u64(n as u64);
        let mut rng = SimRng::new(h.finish());
        let spread = &world.data.prediction;
        let mut within = |most: f64| (2.0 * rng.f64() - 1.0) * most;
        let along = within(spread.aim_mm);
        let yaw = within(spread.yaw_deg);
        let strength = 1.0 + within(spread.strength);
        let aside = dispersion.map(|r| spread_draw(&mut rng, r));
        let mut sim = world.clone();
        sim.rng = SimRng::new(rng.u64());
        sim.scale_strength(strength as f32);
        let shot = match aside {
            Some(aside) => dispersed(shot, aside),
            None => FireCommand {
                pos_mm: shot.pos_mm + world.along_the_face(shot) * along,
                ..shot.clone()
            },
        };
        sim.fire(&FireCommand {
            yaw_deg: shot.yaw_deg + yaw,
            ..shot
        });
        Attempt::fired(sim)
    }

    /// A run of a sim in which the shot has just been fired.
    fn fired(sim: Sim) -> Self {
        Attempt {
            sim,
            steps: 0,
            goal: None,
            look: 0.0,
            end: None,
        }
    }

    /// Go on for a bounded time after the outcome, to see whether this is reached. (What the
    /// fragments do is decided by then. What a fire does much later is not waited for.)
    pub fn going_for(mut self, goal: Option<Goal>) -> Self {
        self.goal = goal;
        self
    }

    /// Sim time of this run, s.
    pub fn time(&self) -> f64 {
        self.sim.time
    }

    /// Something is burning in this run.
    pub fn burning(&self) -> bool {
        self.sim.on_fire()
    }

    /// Take up to `steps` steps. What came of it, once that is decided.
    pub fn advance(&mut self, steps: usize) -> Option<Fate> {
        let without = |outcome| {
            Some(Fate {
                outcome,
                won: false,
            })
        };
        // (There is no such shell.)
        if !self.sim.bodies.iter().any(|b| b.primary) {
            return without(Outcome::Miss);
        }
        for _ in 0..steps {
            self.sim.step();
            self.steps += 1;
            let Some(outcome) = self.sim.report.outcome else {
                if self.steps >= MOST_STEPS {
                    return without(Outcome::Stopped);
                }
                continue;
            };
            let Some(goal) = &self.goal else {
                return without(outcome);
            };
            let now = self.sim.time;
            let p = &self.sim.data.prediction;
            let (after, burning) = (p.after_s, p.burning_s);
            let end = *self.end.get_or_insert(now + after);
            // (A fire can still reach the rounds: it is followed for a while longer.)
            let burns = self.sim.on_fire() && now < end - after + burning;
            let over = (now >= end && !burns) || self.sim.phase() == SimPhase::Idle;
            if now >= self.look || over {
                self.look = now + LOOK_S;
                let progress = self.sim.progress(&goal.rules, 0);
                let won = progress.won(goal.objective, &goal.rules);
                if won || over {
                    return Some(Fate { outcome, won });
                }
            }
        }
        None
    }
}

/// Run `n` of the par check of a way to win made of several `shots`, fired one after the other
/// at `world`: every shot is varied the way the prediction varies one (its own point along the
/// face it is aimed at, and its own yaw), and the strength of what is hit once for the whole run.
/// Each shot but the last runs until it is over (`attack::shoot`); the last runs as a prediction
/// run going for the goal. Whether the goal was reached. With one shot this is run `n` of the
/// prediction of that shot, draw for draw.
pub fn solution_run(
    world: &Session,
    shots: &[FireCommand],
    goal: &Goal,
    seed: u64,
    n: u32,
) -> bool {
    let Some((last, before)) = shots.split_last() else {
        return false;
    };
    let mut h = Fnv::default();
    h.u64(seed);
    h.u64(n as u64);
    let mut rng = SimRng::new(h.finish());
    let spread = world.sim.data.prediction.clone();
    let within = |rng: &mut SimRng, most: f64| (2.0 * rng.f64() - 1.0) * most;
    let mut s = world.clone();
    let varied = |s: &mut Session, rng: &mut SimRng, k: usize, shot: &FireCommand| {
        let along = within(rng, spread.aim_mm);
        let yaw = within(rng, spread.yaw_deg);
        // (Drawn after the first shot's own, as a prediction run draws them.)
        if k == 0 {
            let strength = 1.0 + within(rng, spread.strength);
            s.sim.rng = SimRng::new(rng.u64());
            s.sim.scale_strength(strength as f32);
        }
        FireCommand {
            pos_mm: shot.pos_mm + s.sim.along_the_face(shot) * along,
            yaw_deg: shot.yaw_deg + yaw,
            ..shot.clone()
        }
    };
    for (k, shot) in before.iter().enumerate() {
        let shot = varied(&mut s, &mut rng, k, shot);
        if crate::attack::shoot(&mut s, &shot, goal.objective, &goal.rules)
            .won(goal.objective, &goal.rules)
        {
            return true;
        }
    }
    let shot = varied(&mut s, &mut rng, before.len(), last);
    let mut sim = s.sim;
    sim.fire(&shot);
    let mut run = Attempt::fired(sim).going_for(Some(goal.clone()));
    loop {
        if let Some(f) = run.advance(1024) {
            return f.won;
        }
    }
}

/// The odds of `shot` at `world` (at its resolution) from `runs` runs, one after the other.
pub fn predict(world: &Sim, shot: &FireCommand, seed: u64, runs: u32) -> Odds {
    predict_win(world, shot, None, seed, runs)
}

/// The same with the odds of reaching `goal`.
pub fn predict_win(
    world: &Sim,
    shot: &FireCommand,
    goal: Option<&Goal>,
    seed: u64,
    runs: u32,
) -> Odds {
    predict_spread(world, shot, goal, seed, runs, None)
}

/// The same where shots spread `dispersion` mm (radius) to either side of the aim.
pub fn predict_spread(
    world: &Sim,
    shot: &FireCommand,
    goal: Option<&Goal>,
    seed: u64,
    runs: u32,
    dispersion: Option<f64>,
) -> Odds {
    let mut odds = Odds::default();
    for n in 0..runs {
        let run = Attempt::spread(world, shot, seed, n, dispersion);
        let mut run = run.going_for(goal.cloned());
        let fate = loop {
            if let Some(f) = run.advance(1024) {
                break f;
            }
        };
        odds.add(fate);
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
                p.shot_pa *= f;
                p.rod_pa *= f;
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
            let res = Resolution { cell_mm: 4.0 };
            let spec = ScenarioSpec::single_plate(res, "rha", 40.0, angle, "ap", 760.0);
            let world = Sim::new(&data, SimParams::default(), &spec.setup, 1);
            let across = world.along_the_face(&spec.fire_command()).len();
            let cos = angle.to_radians().cos();
            assert!((across - cos).abs() < 1e-6, "{angle}: {across} for {cos}");
        }
        // Right at the edge of something that stands in front of it.
        let res = Resolution { cell_mm: 4.0 };
        let mut spec = ScenarioSpec::single_plate(res, "rha", 40.0, 0.0, "ap", 760.0);
        let shot = spec.fire_command();
        let mut front = spec.setup.plates[0].clone();
        front.center.x -= 20.0;
        front.center.y = shot.pos_mm.y + 0.5 * front.height_mm;
        spec.setup.plates.push(front);
        let world = Sim::new(&data, SimParams::default(), &spec.setup, 1);
        assert!((world.along_the_face(&shot).len() - 1.0).abs() < 1e-6);
    }

    /// With one shot the par check's run is the prediction's run of that shot, draw for draw.
    #[test]
    fn one_shot_of_a_solution_runs_as_the_prediction_does() {
        use crate::attack::Levels;
        let data = GameData::embedded();
        let Levels { rules, levels } = Levels::embedded(&data);
        let level = levels.iter().find(|l| l.closed.is_none()).unwrap();
        let (params, res) = (SimParams::test_range(), Resolution { cell_mm: 4.0 });
        let world = level.start(&data, res, rules.seed).unwrap();
        let cmd = level
            .fire_command(&data, &params, res, &level.solution[0])
            .unwrap();
        let goal = Goal {
            objective: level.objective,
            rules: rules.clone(),
        };
        for n in 0..2 {
            let mut run =
                Attempt::new(&world.sim, &cmd, rules.seed, n).going_for(Some(goal.clone()));
            let fate = loop {
                if let Some(f) = run.advance(1024) {
                    break f;
                }
            };
            let won = solution_run(&world, std::slice::from_ref(&cmd), &goal, rules.seed, n);
            assert_eq!(won, fate.won, "run {n}");
        }
    }

    /// A weaker world is weaker in all that resists.
    #[test]
    fn strength_goes_for_everything_that_resists() {
        let data = GameData::embedded();
        let res = Resolution { cell_mm: 4.0 };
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
