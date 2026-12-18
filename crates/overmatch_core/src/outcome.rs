//! Shot outcome classification and reporting.

use crate::dummy::CrewResult;
use crate::geom::V2;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Penetrated,
    Ricochet,
    Stopped,
    Shattered,
    Miss,
}

impl Outcome {
    pub fn label(self) -> &'static str {
        match self {
            Outcome::Penetrated => "penetrated",
            Outcome::Ricochet => "ricochet",
            Outcome::Stopped => "stopped",
            Outcome::Shattered => "shattered",
            Outcome::Miss => "miss",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InteractionKind {
    Perforated,
    Ricochet,
    Embedded,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Interaction {
    /// Plate (shape owner id, 1-based).
    pub owner: u16,
    pub kind: InteractionKind,
    pub entry: V2,
    pub entry_speed: f64,
    pub exit_speed: f64,
    pub path_mm: f64,
}

/// Energy that comes into the sim other than with a fired shell (whose energy is
/// `ShotReport::ke_fired_j`), for the energy ledger (tests/ledger.rs). Only a measurement: the
/// state hash leaves it out.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ledger {
    /// Chemical energy set free by charges going off, J.
    pub blast_j: f64,
    /// ...and by what burns, J: what its flames and the push of its gas give the sim (what goes
    /// up in smoke leaves it, and is not counted).
    pub burnt_j: f64,
    /// Momentum the gas of explosions has kept, N s: what its rays still carry when they get
    /// nowhere, or have left after pushing a loose piece, less what particles took from it. The gas
    /// is no matter in the sim, so without it a blast beside loose pieces seems to make momentum.
    pub gas_n_s: V2,
}

impl Ledger {
    /// All chemical energy set free so far, J.
    pub fn chemical_j(&self) -> f64 {
        self.blast_j + self.burnt_j
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ShotReport {
    pub outcome: Option<Outcome>,
    /// Speed of the main penetrator after the last plate, m/s (0 unless penetrated).
    pub residual_velocity: f64,
    pub impact_velocity: f64,
    /// Distance travelled by the shell while in contact with armor, mm.
    pub path_mm: f64,
    pub debris_spawned: usize,
    /// Particles slowed down because they were thrown faster than what threw them (a bug;
    /// see `Sim::throw`).
    pub debris_guard_trips: usize,
    pub peak_stress_mpa: f32,
    /// Surviving share of the penetrator mass in the main body.
    pub penetrator_mass_frac: f64,
    pub shattered: bool,
    pub interactions: Vec<Interaction>,
    pub decided_at_s: Option<f64>,
    pub first_contact_s: Option<f64>,
    /// Substeps taken from first contact until the outcome was decided.
    pub impact_substeps: u64,
    pub cells_destroyed: usize,
    pub cells_moved: usize,
    /// Kinetic energy of the shell as fired (translation + spin), J.
    pub ke_fired_j: f64,
    /// Heat deposited by contact and fragment work (shell, plate and debris), J. Never
    /// more than the kinetic energy lost (see `Sim::kinetic_energy_j`).
    pub heat_j: f64,
    /// The dummies this shot hit.
    #[serde(default)]
    pub crew: Vec<CrewResult>,
}
