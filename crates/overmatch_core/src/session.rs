//! A sim together with everything that was done to it, so it can be run again from nothing.
//!
//! The sim is a function of its inputs: the setup it was built from, the seed, and what was
//! done to it at which step. A session keeps that log next to the live sim. Running the log
//! again must give the same state, bit for bit; that is the replay check.

use crate::crew::DummySpec;
use crate::data::GameData;
use crate::geom::V2;
use crate::params::SimParams;
use crate::range::{PlateSpec, RangeSetup};
use crate::sim::{FireCommand, Sim};
use crate::tank::{TankDef, TankSpec};
use crate::terrain::Terrain;
use serde::{Deserialize, Serialize};

/// Something done to the sim from outside.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Input {
    Fire(FireCommand),
    /// `Sim::set_plate`.
    SetPlate {
        index: usize,
        spec: Option<PlateSpec>,
    },
    /// The tanks there are from now on. (Those that stand stay as they are.)
    SetTankData(Vec<TankDef>),
    /// `Sim::set_tank`.
    SetTank {
        index: usize,
        spec: Option<TankSpec>,
    },
    /// `Sim::set_dummy`.
    SetDummy {
        index: usize,
        spec: Option<DummySpec>,
    },
    /// `Sim::move_dummy`.
    MoveDummy {
        index: usize,
        to: V2,
    },
    /// `Sim::change_dummy`.
    ChangeDummy {
        index: usize,
        role: String,
        pose: String,
    },
    /// All that is to be put on the range for now is there: `Sim::seat_crew`.
    SeatCrew,
    /// `Sim::set_terrain`.
    SetTerrain {
        index: usize,
        spec: Option<Terrain>,
    },
}

/// Seed and inputs: all a replay needs besides the data files.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InputLog {
    pub params: SimParams,
    /// Plates, tanks, dummies and sim resolution at the start.
    pub setup: RangeSetup,
    pub seed: u64,
    /// Each input with the number of steps the sim had taken when it was applied.
    pub inputs: Vec<(u64, Input)>,
}

impl InputLog {
    /// Start over from the beginning, to run as far as `to_step`.
    pub fn rerun(&self, data: &GameData, to_step: u64) -> Rerun {
        Rerun {
            sim: Sim::new(data, self.params.clone(), &self.setup, self.seed),
            inputs: self.inputs.clone(),
            next: 0,
            to_step,
        }
    }
}

fn apply(sim: &mut Sim, input: &Input) {
    match input {
        Input::Fire(cmd) => {
            sim.fire(cmd);
        }
        Input::SetPlate { index, spec } => sim.set_plate(*index, spec.clone()),
        Input::SetTankData(tanks) => sim.data.tanks = tanks.clone(),
        Input::SetTank { index, spec } => sim.set_tank(*index, spec.clone()),
        Input::SetDummy { index, spec } => sim.set_dummy(*index, spec.clone()),
        Input::MoveDummy { index, to } => sim.move_dummy(*index, *to),
        Input::SeatCrew => sim.seat_crew(),
        Input::SetTerrain { index, spec } => sim.set_terrain(*index, spec.clone()),
        Input::ChangeDummy { index, role, pose } => {
            sim.change_dummy(*index, role.clone(), pose.clone())
        }
    }
}

/// A log being run again.
pub struct Rerun {
    pub sim: Sim,
    inputs: Vec<(u64, Input)>,
    next: usize,
    to_step: u64,
}

impl Rerun {
    /// Take up to `n` steps. True once it has arrived at its last step.
    pub fn advance(&mut self, n: u64) -> bool {
        for _ in 0..n {
            while let Some((at, input)) = self.inputs.get(self.next)
                && *at <= self.sim.steps
            {
                apply(&mut self.sim, input);
                self.next += 1;
            }
            if self.sim.steps >= self.to_step {
                return true;
            }
            self.sim.step();
        }
        self.sim.steps >= self.to_step && self.next == self.inputs.len()
    }
}

#[derive(Clone)]
pub struct Session {
    pub sim: Sim,
    pub log: InputLog,
}

impl Session {
    pub fn new(data: &GameData, params: SimParams, setup: &RangeSetup, seed: u64) -> Self {
        Session {
            sim: Sim::new(data, params.clone(), setup, seed),
            log: InputLog {
                params,
                setup: setup.clone(),
                seed,
                inputs: Vec::new(),
            },
        }
    }

    pub fn fire(&mut self, cmd: &FireCommand) {
        self.input(Input::Fire(cmd.clone()));
    }

    pub fn set_plate(&mut self, index: usize, spec: Option<PlateSpec>) {
        self.input(Input::SetPlate { index, spec });
    }

    /// Do something to the sim and log it.
    pub fn input(&mut self, input: Input) {
        apply(&mut self.sim, &input);
        self.log.inputs.push((self.sim.steps, input));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Resolution;

    /// Two shots with lasting damage and an edit between them, run again from the log alone
    /// (through text, as a file would be), give the same state.
    #[test]
    fn a_log_runs_again_to_the_same_state() {
        let data = GameData::embedded();
        for cell_mm in [2.0, 4.0] {
            let setup = RangeSetup::single_plate(Resolution { cell_mm }, "rha", 50.0, 25.0);
            let mut s = Session::new(&data, SimParams::default(), &setup, 42);
            let cmd = FireCommand {
                shell: "ap".into(),
                pos_mm: setup.plates[0].center - V2::new(400.0, 0.0),
                vel: V2::new(760.0, 0.0),
                yaw_deg: 0.0,
            };
            s.fire(&cmd);
            for _ in 0..1500 {
                s.sim.step();
            }
            let mut moved = setup.plates[0].clone();
            moved.center.x += 220.0;
            moved.thickness_mm = 30.0;
            s.set_plate(1, Some(moved));
            for _ in 0..40 {
                s.sim.step();
            }
            s.fire(&cmd);
            for _ in 0..1500 {
                s.sim.step();
            }
            let text = ron::to_string(&s.log).unwrap();
            let log: InputLog = ron::from_str(&text).unwrap();
            assert_eq!(log, s.log);
            let mut again = log.rerun(&data, s.sim.steps);
            while !again.advance(100) {}
            assert_eq!(again.sim.state_hash(), s.sim.state_hash(), "{cell_mm} mm");
            // ...and not to the same state with another seed.
            let other = InputLog { seed: 43, ..log };
            let mut again = other.rerun(&data, s.sim.steps);
            while !again.advance(100) {}
            assert_ne!(again.sim.state_hash(), s.sim.state_hash(), "{cell_mm} mm");
        }
    }
}
