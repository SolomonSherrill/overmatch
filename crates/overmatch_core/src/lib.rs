//! Overmatch simulation core.
//!
//! Pure Rust, no engine dependency. Everything that affects outcomes lives here: the cell
//! grid, materials, shells, the stress and temperature fields, debris and outcome logic.
//! The Bevy game only reads this state and sends commands.
//!
//! Units: millimetres for grid and armor geometry, metres per second for velocities,
//! kilograms, seconds. Stress is stored in MPa.

pub mod calibration;
pub mod cost;
pub mod data;
pub mod debris;
pub mod flight;
pub mod geom;
pub mod grid;
pub mod hash;
pub mod outcome;
pub mod params;
pub mod range;
pub mod rng;
pub mod scenario;
pub mod shell;
pub mod sim;

mod contact;
mod fields;
#[cfg(test)]
mod fields_test;

pub use data::{GameData, MatId, MaterialDef, ShellDef, AIR};
pub use geom::{Shape, V2};
pub use grid::Grid;
pub use outcome::{Outcome, ShotReport};
pub use params::{Resolution, SimParams};
pub use range::{PlateSpec, RangeSetup};
pub use sim::{FireCommand, Sim, SimPhase};
