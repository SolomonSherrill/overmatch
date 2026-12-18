//! Simulation resolution and tuning constants.

use serde::{Deserialize, Serialize};

/// How thick the slice is that everything lies in, mm. The game is 2D: this one number turns the
/// area of a cell, of plate, crew or anything else, into a mass and a strength, and nothing has
/// any other depth. (Except for shells: they keep their real mass and caliber.)
pub const SLICE_MM: f64 = 40.0;

/// How wide a fragment of `kg` is in the picture, mm: a square as deep as the slice.
pub fn fragment_mm(kg: f64, rho: f64) -> f64 {
    1e3 * (kg / (rho * SLICE_MM * 1e-3)).max(0.0).sqrt()
}

/// Sim resolution: the size of one cell in millimetres. This changes the physics
/// (it is a sim input), so replays, saved setups and prediction caches store it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Resolution {
    pub cell_mm: f32,
}

impl Resolution {
    /// Presets offered to the player: (label, cell size mm). Values picked by benchmark. (There was
    /// one of 8 mm: a shell or a rod only a few cells wide did not behave as with finer ones.)
    pub const PRESETS: [(&'static str, f32); 2] = [("Fine", 2.0), ("Standard", 4.0)];
    pub const DEFAULT: Resolution = Resolution { cell_mm: 4.0 };

    pub fn preset(i: usize) -> Resolution {
        Resolution {
            cell_mm: Self::PRESETS[i.min(Self::PRESETS.len() - 1)].1,
        }
    }
}

impl Default for Resolution {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Physics tuning constants. These are code, not player data: they calibrate the model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SimParams {
    /// Size of the simulated window, mm.
    pub window_w_mm: f32,
    pub window_h_mm: f32,
    /// Quasi-static penetration resistance R = resist_k * yield strength: what a material resists
    /// fragments and blasts with, what a shell's nose bears, and what anything but a ductile metal
    /// resists a shell's nose with.
    pub resist_k: f32,
    /// What a plate of ductile metal (one with `data::Flow`) resists the nose of a shell with,
    /// R = shot_k * yield strength. The head-on calibration constant, against the published
    /// figures (`tests/references.rs`). Deep in RHA it comes to shot_k * deep_k = 2.9 times the
    /// yield strength, 3.4 with the strain rate of a nose (`data::Flow`): close to what it takes to
    /// open a cavity in a thick shell of the steel (Hill: 2/3 (1 + ln(E / 3Y)) = 3.5 to 3.75).
    /// Only a shell's nose: a loose chunk pressing flat on a plate meets `resist_k`.
    pub shot_k: f32,
    /// The same against a long rod that wears away as it goes (`calibration::is_long_rod`): an
    /// eroding rod meets the plate at twice the speed of full-calibre shot and drives a deeper,
    /// narrower hole, and Tate's target resistance measured with rods is higher than what stops
    /// rigid shot. Calibrated on its own, against the rods' references.
    pub rod_k: f32,
    /// Dynamic resistance term coefficient: P = R + dyn_coeff * 0.5 * rho * v^2.
    pub dyn_coeff: f32,
    /// How fast a shell cell erodes once contact pressure exceeds its own strength.
    pub erosion_rate: f32,
    /// Dynamic spall strength = spall_factor * uts.
    pub spall_factor: f32,
    /// Time for tension above spall strength to break a cell, us.
    pub spall_time_us: f32,
    /// Stress / velocity damping, 1/us.
    pub p_damping: f32,
    pub v_damping: f32,
    /// Elastic recovery time of displacement, us. Persistent motion beyond this
    /// becomes plastic flow (bulging).
    pub elastic_recovery_us: f32,
    /// Shear strain at failure = elongation * strain_factor.
    pub strain_factor: f32,
    /// Surface cooling time constant, s.
    pub cool_time_s: f32,
    /// Fraction of contact work that heats the plate (plastic work turned to heat). At
    /// most 0.5: the shell's heat comes out of the other half.
    pub heat_fraction: f32,
    /// Share of the plate's heat that stays in the crater wall beside the nose; the rest
    /// heats the material being cut, which leaves as hot ejecta.
    pub wall_heat_share: f32,
    /// Share of the shell's own plastic work (erosion, wear) and its half of the
    /// sliding friction that turns into heat in its contact cells (Taylor-Quinney).
    pub shell_heat_fraction: f32,
    pub max_debris: usize,
    /// Usual mass of a debris particle, kg: lighter bits are thrown together (about an
    /// 11 mm steel cube).
    pub debris_mass_kg: f32,
    /// Courant number for the stress solver.
    pub cfl: f32,
    /// Fraction of consumed plate material pushed ahead of the shell (released as
    /// behind-armor debris on exit); the rest splashes back out of the crater.
    pub push_ahead_fraction: f32,
    /// Bending stress multiplier for shell fracture under side load.
    pub bending_k: f32,
    /// Size effect: target resistance scales with (d_ref / d)^size_exponent, where d is
    /// the penetrator diameter (smaller penetrators meet stronger material response).
    pub size_ref_mm: f32,
    pub size_exponent: f32,
    /// How far behind the contact a free surface still weakens the plate, in radii of what pushes
    /// on it: as far as the steel around a hole yields when it is opened deep inside (cavity
    /// expansion: (E / 3(1 - nu)Y)^(1/3) = 4.7 radii from the middle for armor steel).
    pub yield_reach: f32,
    /// Resistance to a shell that deep, as a multiple of `resist_k` times the yield strength. (What
    /// a plate averages over its thickness is well below it.)
    pub deep_k: f32,
    /// Core-to-carrier bond shear strength as a fraction of the carrier's tensile strength.
    pub carrier_bond_factor: f32,
    /// Dynamic shear strength for plugging = plug_shear_k * yield strength.
    pub plug_shear_k: f32,
    /// A hit wakes a sleeping body if it would change its speed (at the point hit) by
    /// more than this, m/s.
    pub wake_dv: f32,
    /// Cooling time constant of shells and chunks, s.
    pub body_cool_time_s: f32,
    /// Maximum number of rigid chunks awake at once (beyond that, debris particles).
    pub max_chunks: usize,
    /// Loose chunks break when their bulk impact stress exceeds this times the UTS
    /// of their weakest material.
    pub chunk_fracture_k: f32,
    /// A snapping core shatters over this many of its diameters, times its brittleness and
    /// the overstress (stress / strength - 1).
    pub snap_crush: f32,
    /// How far a nose can be driven into something too hard for it before it goes to pieces, in
    /// calibres, if it meets twice the pressure it bears over its whole width, at a speed at which
    /// its own dynamic pressure (1/2 rho v^2) is as much as its strength. At less of either it gets
    /// further in proportion: pressure opens the cracks, and the inertia of the shell behind them
    /// drives them on (Johnson's damage number).
    pub nose_crack_k: f32,
    /// Pressure at which cracks start in a nose, as a share of that at which it flows: hardened
    /// steel cracks before all of it gives way. (Not inside a cap: what holds it from the side keeps
    /// the cracks shut, and it bears all of that.) This and `nose_crack_k` are fitted to which noses
    /// are to break (tests/physics.rs, `thick_armor_breaks_fast_uncapped_ap_at_every_cell_size`).
    pub nose_bears: f32,
    /// Plastic nose wear below the erosion threshold: millimetres of nose worn per
    /// millimetre of travel, per unit of overpressure (contact pressure / shell yield - 1).
    pub wear_k: f32,
    /// Plastic bending rate between yield and fracture, rad/s per unit overstress.
    pub plastic_bend_rate: f32,
    /// Largest total plastic bend before the shell is treated as folded, rad.
    pub max_plastic_bend: f32,
    /// Crater damage: integrity lost per unit plastic strain / failure strain.
    pub crater_damage_k: f32,
    /// Crater flow: how far yielding ductile material is pushed per unit strain.
    pub crater_flow_k: f32,
}

impl SimParams {
    /// The test range in the game: room for a tank and what stands around it. Only what is
    /// there takes memory and time, so its size is free. (The default is a smaller window.)
    pub fn test_range() -> Self {
        SimParams {
            window_w_mm: 12_000.0,
            window_h_mm: 4_500.0,
            ..Default::default()
        }
    }
}

impl Default for SimParams {
    fn default() -> Self {
        SimParams {
            window_w_mm: 1600.0,
            window_h_mm: 900.0,
            resist_k: 3.8,
            shot_k: 1.6,
            rod_k: 3.0,
            dyn_coeff: 1.0,
            erosion_rate: 0.6,
            spall_factor: 2.5,
            spall_time_us: 2.0,
            p_damping: 0.004,
            v_damping: 0.004,
            elastic_recovery_us: 40.0,
            strain_factor: 20.0,
            cool_time_s: 2.0,
            heat_fraction: 0.5,
            wall_heat_share: 0.5,
            shell_heat_fraction: 0.9,
            max_debris: 30_000,
            debris_mass_kg: 0.012,
            wake_dv: 0.3,
            body_cool_time_s: 4.0,
            cfl: 0.6,
            push_ahead_fraction: 0.6,
            bending_k: 1.0,
            size_ref_mm: 76.2,
            size_exponent: 0.1,
            yield_reach: 4.7,
            deep_k: 1.84,
            carrier_bond_factor: 0.15,
            plug_shear_k: 1.2,
            max_chunks: 48,
            chunk_fracture_k: 1.0,
            snap_crush: 0.25,
            nose_crack_k: 0.011,
            nose_bears: 0.44,
            wear_k: 0.2,
            plastic_bend_rate: 300.0,
            max_plastic_bend: 0.6,
            crater_damage_k: 1.5,
            crater_flow_k: 0.6,
        }
    }
}
