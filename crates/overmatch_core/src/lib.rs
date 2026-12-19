//! Overmatch simulation core.
//!
//! Pure Rust, no engine dependency. Everything that affects outcomes lives here: the cell
//! grid, materials, shells, the stress and temperature fields, debris and outcome logic.
//! The Bevy game only reads this state and sends commands.
//!
//! Units: millimetres for grid and armor geometry, metres per second for velocities,
//! kilograms, seconds. Stress is stored in MPa.

// Physics routines naturally take many scalar parameters; bundling them into
// one-off structs would only obscure the formulas.
#![allow(clippy::too_many_arguments)]

// The stress kernels would silently fall back to scalar code, at half the speed.
#[cfg(all(target_arch = "wasm32", not(target_feature = "simd128")))]
compile_error!("wasm builds need SIMD: -C target-feature=+simd128 (see .cargo/config.toml)");

pub mod aim;
pub mod attack;
pub mod blast;
pub mod calibration;
mod chunks;
mod collide;
pub mod cost;
mod crater;
pub mod crew;
pub mod damage;
pub mod data;
pub mod debris;
pub mod dummy;
pub mod events;
pub mod field;
pub mod fire;
pub mod flesh;
pub mod flight;
pub mod fuze;
pub mod geom;
pub mod grid;
pub mod gun;
pub mod hash;
pub mod jet;
pub mod loose;
pub mod marks;
pub mod modules;
pub mod nose;
pub mod outcome;
pub mod overlap;
mod pack;
pub mod params;
pub mod penetration;
pub mod plane;
pub mod predict;
pub mod probe;
pub mod pushed;
pub mod ragdoll;
pub mod range;
pub mod raster;
pub mod ratings;
pub mod recording;
pub mod references;
pub mod rest;
pub mod rng;
pub mod round;
pub mod scenario;
pub mod session;
pub mod setup;
pub mod shell;
pub mod showcase;
pub mod sim;
pub mod spall;
mod state_hash;
pub mod stood;
pub mod tank;
pub mod terrain;
#[doc(hidden)]
pub mod testing;
pub mod tracks;
mod wave;

mod contact;
mod fields;
#[cfg(test)]
mod fields_test;
pub mod share;

pub use blast::{Blast, Casing};
pub use crew::{BodyPart, Cut, DummySpec};
pub use data::{AIR, GameData, MatId, MaterialDef, ShellDef};
pub use dummy::{Condition, CrewState};
pub use events::{EventKind, SimEvent};
pub use geom::{Shape, V2};
pub use grid::Grid;
pub use gun::Gun;
pub use outcome::{Ledger, Outcome, ShotReport};
pub use params::{Resolution, SimParams};
pub use predict::Odds;
pub use range::{PlateSpec, RangeSetup};
pub use session::{Input, InputLog, Session};
pub use setup::SavedSetup;
pub use shell::{Body, BodyKind};
pub use sim::{FireCommand, Sim, SimPhase};
pub use tank::{Facing, Section, TankDef, TankSpec};
pub use terrain::Terrain;
