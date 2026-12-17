//! Calibration against empirical penetration estimates at 0 degrees.
//!
//! Reference: the De Marre formula, the classic empirical estimate for kinetic
//! penetrators against rolled homogeneous armor:
//!     v = K * t^0.7 * d^0.75 / m^0.5   (t, d in dm, m in kg, v in m/s, K = 2400)
//! applied to the penetrator (the whole shot for AP, the tungsten carbide core for APCR).
//! The sim's ballistic limit thickness (thickest RHA plate it still perforates) is found
//! by bisection and compared with the formula.

use crate::data::GameData;
use crate::outcome::Outcome;
use crate::params::{Resolution, SimParams};
use crate::scenario::{ScenarioSpec, run_with};
use crate::shell::{build_cells, cap_of};

pub const DEMARRE_K: f64 = 2400.0;

/// Penetrator diameter (mm) and mass (kg) as the formula sees them, with the cap if it has one.
pub fn penetrator_of(data: &GameData, shell: &str) -> (f64, f64) {
    let def = data.shell(shell).expect("shell");
    let has_body = def.legend.iter().any(|e| !e.penetrator && !e.cap);
    if !has_body {
        return (def.caliber_mm, def.mass_kg);
    }
    // Geometric core: fine resolution build.
    let mut cells = build_cells(def, data, 0.5);
    let cap = cap_of(def, data);
    cells.retain(|c| c.penetrator || cap == Some(c.mat));
    let m: f64 = cells.iter().map(|c| c.mass).sum();
    let r = cells.iter().map(|c| c.b.abs() + 0.25).fold(0.0, f64::max);
    (2.0 * r, m)
}

/// What of it is hard core, kg: without its cap.
pub fn core_kg(data: &GameData, shell: &str) -> f64 {
    let def = data.shell(shell).expect("shell");
    if !def.legend.iter().any(|e| e.cap) {
        return penetrator_of(data, shell).1;
    }
    let cells = build_cells(def, data, 0.5);
    cells.iter().filter(|c| c.penetrator).map(|c| c.mass).sum()
}

/// The energy of the explosive in it, MJ.
pub fn filler_mj(data: &GameData, shell: &str) -> f64 {
    let def = data.shell(shell).expect("shell");
    let energy = |id: &str| {
        let m = data.material_id(id)?;
        Some(data.mat(m).detonates.as_ref()?.energy_mj_kg as f64)
    };
    if def.legend.iter().all(|e| energy(&e.material).is_none()) {
        return 0.0;
    }
    let cells = build_cells(def, data, 0.5);
    let of = |m: crate::MatId| energy(&data.mat(m).id).unwrap_or(0.0);
    cells.iter().map(|c| c.mass * of(c.mat)).sum()
}

/// De Marre penetration estimate (mm of RHA at 0 degrees).
pub fn demarre_mm(diameter_mm: f64, mass_kg: f64, v: f64) -> f64 {
    let d = diameter_mm / 100.0;
    let t = (v * mass_kg.sqrt() / (DEMARRE_K * d.powf(0.75))).powf(1.0 / 0.7);
    t * 100.0
}

/// RHA gone through head on at `v` m/s by the empirical formula, mm.
pub fn empirical_mm(data: &GameData, shell: &str, v: f64) -> f64 {
    let (d, m) = penetrator_of(data, shell);
    demarre_mm(d, m, v)
}

/// Does the shell perforate an RHA plate of this thickness at 0 degrees?
pub fn perforates(
    data: &GameData,
    params: &SimParams,
    res: Resolution,
    shell: &str,
    v: f64,
    t_mm: f64,
    seed: u64,
) -> bool {
    let mut spec = ScenarioSpec::single_plate(res, "rha", t_mm, 0.0, shell, v);
    spec.seed = seed;
    let (r, _) = run_with(data, params, &spec);
    r.outcome == Some(Outcome::Penetrated)
}

/// Do most of three slightly different shots (seed, a fraction of a degree of yaw
/// and a few mm of aim) perforate? Near the limit single outcomes flip on details
/// such as whether the last layer plugs out; the majority is the ballistic limit.
pub fn perforates_mostly(
    data: &GameData,
    params: &SimParams,
    res: Resolution,
    shell: &str,
    v: f64,
    t_mm: f64,
) -> bool {
    let mut yes = 0;
    for k in 0..3u64 {
        let mut spec = ScenarioSpec::single_plate(res, "rha", t_mm, 0.0, shell, v);
        spec.seed = 1 + k;
        spec.yaw_deg = (k as f64 - 1.0) * 0.4;
        spec.aim.y += (k as f64 - 1.0) * 3.0;
        let (r, _) = run_with(data, params, &spec);
        if r.outcome == Some(Outcome::Penetrated) {
            yes += 1;
        }
        // Decided early.
        if yes >= 2 || (k + 1 - yes) >= 2 {
            break;
        }
    }
    yes >= 2
}

/// Sim ballistic limit thickness (mm) by bisection between lo and hi.
pub fn ballistic_limit(
    data: &GameData,
    params: &SimParams,
    res: Resolution,
    shell: &str,
    v: f64,
    lo: f64,
    hi: f64,
    iters: usize,
) -> f64 {
    let (mut lo, mut hi) = (lo, hi);
    for _ in 0..iters {
        let mid = 0.5 * (lo + hi);
        if perforates_mostly(data, params, res, shell, v, mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

/// Plates and shots `angled_limit` tries.
#[derive(Clone, Debug)]
pub struct LimitSweep {
    /// Thickness of the thinnest plate and the step to the next, mm.
    pub from_mm: f64,
    pub step_mm: f64,
    pub plates: usize,
    /// Shots at each plate.
    pub shots: u64,
}

impl LimitSweep {
    /// Plates from thin to thicker than any stock shell goes through at `deg`.
    pub fn for_angle(deg: f64, shots: u64) -> Self {
        let step_mm = if deg < 40.0 {
            8.0
        } else if deg < 55.0 {
            6.0
        } else {
            4.0
        };
        LimitSweep {
            from_mm: step_mm,
            step_mm,
            plates: 22,
            shots,
        }
    }
}

/// How thick a plate a shell goes through, over many slightly different shots.
#[derive(Clone, Debug)]
pub struct AngledLimit {
    pub mm: f64,
    /// Plate thickness, mm, and how many of the shots went through.
    pub through: Vec<(f64, u64)>,
}

/// Penetration at `deg` from the plate's normal, at muzzle velocity: every plate of the
/// sweep gets shots that differ by a little yaw and aim, and counts for the share of them
/// that goes through. Unlike a bisection this does not hang on one lucky shot where the
/// shell is near its breaking point and outcomes are mixed over a range of plates.
pub fn angled_limit(
    data: &GameData,
    params: &SimParams,
    res: Resolution,
    shell: &str,
    deg: f64,
    sweep: &LimitSweep,
) -> AngledLimit {
    let v = data.shell(shell).expect("shell").muzzle_velocity;
    let mut through = Vec::new();
    let mut mm = sweep.from_mm - 0.5 * sweep.step_mm;
    let mut misses = 0;
    for n in 0..sweep.plates {
        let t = sweep.from_mm + n as f64 * sweep.step_mm;
        let mut yes = 0;
        for k in 0..sweep.shots {
            let mut spec = ScenarioSpec::single_plate(res, "rha", t, deg, shell, v);
            let x = (k as f64 + 0.5) / sweep.shots as f64 - 0.5;
            spec.seed = 1 + k;
            spec.yaw_deg = x;
            spec.aim.y += 8.0 * ((k * 5 % sweep.shots) as f64 / sweep.shots as f64 - 0.5);
            if run_with(data, params, &spec).0.outcome == Some(Outcome::Penetrated) {
                yes += 1;
            }
        }
        through.push((t, yes));
        mm += sweep.step_mm * yes as f64 / sweep.shots as f64;
        // Two plates in a row that nothing goes through: so it is for thicker ones.
        misses = if yes == 0 { misses + 1 } else { 0 };
        if misses == 2 {
            break;
        }
    }
    AngledLimit { mm, through }
}
