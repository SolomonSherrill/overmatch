//! Deterministic event stream. The sim appends events in step order; the game reads
//! them for game feel (screen shake), the shot report and (later) sound. Events
//! never feed back into the simulation.

use crate::crew::BodyPart;
use crate::data::MatId;
use crate::dummy::CrewState;
use crate::geom::V2;
use crate::outcome::Outcome;

#[derive(Clone, Debug, PartialEq)]
pub enum EventKind {
    Fired {
        shell: String,
        speed: f64,
    },
    /// A shell (or shell piece) starts touching a plate.
    Impact {
        owner: u16,
        material: MatId,
        speed: f64,
        energy_j: f64,
        obliquity_deg: f64,
    },
    Perforation {
        owner: u16,
        exit_speed: f64,
    },
    Ricochet {
        owner: u16,
        speed: f64,
    },
    Embedded {
        owner: u16,
    },
    /// The penetrator lost more than half its mass.
    Shatter {
        penetrator_frac: f64,
    },
    /// A shear plug was punched out of a plate.
    Plug {
        owner: u16,
        mass_kg: f64,
    },
    /// Several cells failed in tension in one step.
    SpallBurst {
        cells: u32,
    },
    /// A piece of plate broke free.
    PlateFracture {
        cells: u32,
    },
    /// A loose chunk broke apart under impact.
    ChunkFracture {
        cells: u32,
        pieces: u32,
    },
    /// A chunk came to rest and became solid cells again.
    ChunkSettled {
        cells: u32,
    },
    /// A particle was about to leave faster than whatever threw it could make it (a bug
    /// caught by the guard in `Sim::throw`; its speed was cut to `source`).
    DebrisGuard {
        speed: f64,
        source: f64,
    },
    Outcome {
        outcome: Outcome,
    },
    /// The first cell of something caught fire.
    Ignited {
        owner: u16,
        material: MatId,
    },
    /// The propellant of an ammo rack caught fire, or a shell in it went off. Once for each rack.
    CookOff {
        /// Which tank, and which of its modules.
        tank: u16,
        module: u16,
    },
    /// A charge went off.
    Explosion {
        kg: f64,
        energy_j: f64,
    },
    /// Something went into a part of a dummy (1-based), and out again or stayed there.
    CrewHit {
        dummy: u16,
        part: BodyPart,
        /// How fast it came in, m/s.
        speed: f64,
        /// What it left there, J.
        energy_j: f64,
        /// Which way it went.
        dir: V2,
    },
    /// A limb (or a head) came off.
    CrewSevered {
        dummy: u16,
        part: BodyPart,
    },
    CrewState {
        dummy: u16,
        state: CrewState,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct SimEvent {
    pub time: f64,
    pub step: u64,
    pub pos: V2,
    pub kind: EventKind,
}
