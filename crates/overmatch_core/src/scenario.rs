//! Headless scenarios: one shot at a plate setup, run to an outcome.
//! Used by tests, the scenario example, the benchmark and replays.

use crate::data::GameData;
use crate::geom::V2;
use crate::outcome::ShotReport;
use crate::params::{Resolution, SimParams};
use crate::range::{PlateSpec, RangeSetup};
use crate::setup::DirectShot;
use crate::sim::{FireCommand, Sim};

#[derive(Clone, Debug, PartialEq)]
pub struct ScenarioSpec {
    pub setup: RangeSetup,
    pub shell: String,
    /// Impact velocity, m/s.
    pub velocity: f64,
    /// Direction of travel, degrees (0 = toward +x).
    pub direction_deg: f64,
    /// Yaw of the shell axis relative to its velocity, degrees.
    pub yaw_deg: f64,
    /// Point the shell is aimed at, mm.
    pub aim: V2,
    pub seed: u64,
    /// Keep simulating this long after the outcome is decided (debris, stress), s.
    pub settle_s: f64,
}

impl ScenarioSpec {
    pub fn single_plate(
        res: Resolution,
        material: &str,
        thickness_mm: f64,
        angle_deg: f64,
        shell: &str,
        velocity: f64,
    ) -> Self {
        let setup = RangeSetup::single_plate(res, material, thickness_mm, angle_deg);
        let aim = setup.plates[0].center;
        ScenarioSpec {
            setup,
            shell: shell.to_string(),
            velocity,
            direction_deg: 0.0,
            yaw_deg: 0.0,
            aim,
            seed: 1,
            settle_s: 0.0,
        }
    }

    pub fn with_plates(mut self, plates: Vec<PlateSpec>) -> Self {
        self.setup.plates = plates;
        self
    }

    pub fn fire_command(&self) -> FireCommand {
        DirectShot {
            velocity: self.velocity,
            direction_deg: self.direction_deg,
            yaw_deg: self.yaw_deg,
            aim: self.aim,
        }
        .fire_command(&self.shell)
    }
}

/// Build the sim, fire, and run until the outcome is decided (plus `settle_s`).
pub fn run_with(data: &GameData, params: &SimParams, spec: &ScenarioSpec) -> (ShotReport, Sim) {
    let mut sim = Sim::new(data, params.clone(), &spec.setup, spec.seed);
    sim.fire(&spec.fire_command());
    finish(&mut sim, spec.settle_s);
    (sim.report.clone(), sim)
}

/// Run a fired shot until its outcome is decided, plus `settle_s`.
pub fn finish(sim: &mut Sim, settle_s: f64) {
    let mut decided_at: Option<f64> = None;
    for _ in 0..4_000_000u32 {
        sim.step();
        if let Some(t) = sim.report.decided_at_s {
            let t0 = *decided_at.get_or_insert(t);
            if sim.time - t0 >= settle_s {
                break;
            }
        }
    }
}

pub fn run(spec: &ScenarioSpec) -> ShotReport {
    let data = GameData::embedded();
    run_with(&data, &SimParams::default(), spec).0
}
