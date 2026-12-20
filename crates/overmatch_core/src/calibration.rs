//! Calibration against empirical penetration estimates at 0 degrees.
//!
//! Reference: the De Marre formula, the classic empirical estimate for kinetic
//! penetrators against rolled homogeneous armor:
//!     v = K * t^0.7 * d^0.75 / m^0.5   (t, d in dm, m in kg, v in m/s, K = 1800)
//! applied to the penetrator (the whole shot for AP, the tungsten carbide core for APCR).
//! The sim's ballistic limit thickness (thickest RHA plate it still perforates) is found
//! by bisection and compared with the formula.

use crate::data::GameData;
use crate::outcome::Outcome;
use crate::params::{Resolution, SimParams};
use crate::scenario::{ScenarioSpec, run_with};
use crate::shell::{build_cells, cap_of};

/// Fitted to the firing trials of the M79 shot (references.ron, Aberdeen 1949, Navy ballistic limits:
/// 76.2 mm at 461 m/s gives K = 1780, 101.6 mm at 582.5 m/s 1840). Used only where no figures for the
/// round were published (`tests/references.rs`).
pub const DEMARRE_K: f64 = 1800.0;

/// Penetrator diameter (mm) and mass (kg) as the formula sees them, with the cap if it has one.
pub fn penetrator_of(data: &GameData, shell: &str) -> (f64, f64) {
    penetrator_of_def(data, data.shell(shell).expect("shell"))
}

/// The same, of a shell given whole.
pub fn penetrator_of_def(data: &GameData, def: &crate::data::ShellDef) -> (f64, f64) {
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

/// What of its penetrator (as `core_kg` counts it) is explosive filler, kg.
pub fn filler_in_core_kg(data: &GameData, shell: &str) -> f64 {
    let def = data.shell(shell).expect("shell");
    let fills = |id: &str| {
        data.material_id(id)
            .is_some_and(|m| data.mat(m).detonates.is_some())
    };
    if def.legend.iter().all(|e| !fills(&e.material)) {
        return 0.0;
    }
    let cells = build_cells(def, data, 0.5);
    let core = |c: &&crate::shell::ShellCell| {
        c.penetrator || !def.legend.iter().any(|e| !e.penetrator && !e.cap)
    };
    cells
        .iter()
        .filter(core)
        .filter(|c| fills(&data.mat(c.mat).id))
        .map(|c| c.mass)
        .sum()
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

/// What a long rod goes through, after W. Lanz and W. Odermatt (longrods.ch, perforation limit of a
/// finite plate, tungsten alloy): mm along the line of fire.
///     P = a Lw coth(b0 + b1 Lw/D) cos(deg)^m sqrt(rho_p/rho_t) exp(-s2 / (rho_p v^2)),
///     s2 = (c0 + c1 BHN) BHN, v in km/s
/// with a = 0.994, b0 = 0.283, b1 = 0.0656, m = -0.224, c0 = 134.5, c1 = -0.148.
/// `length_mm` is the working length: a tip counts as the cylinder of its mass.
pub fn lanz_odermatt_mm(
    (length_mm, diameter_mm, rho_p): (f64, f64, f64),
    (rho_t, bhn): (f64, f64),
    v: f64,
    deg: f64,
) -> f64 {
    let s2 = (134.5 - 0.148 * bhn) * bhn;
    let slender = 1.0 / (0.283 + 0.0656 * length_mm / diameter_mm).tanh();
    let slope = deg.to_radians().cos().powf(-0.224);
    let speed = (-s2 / (rho_p * (v * 1e-3).powi(2))).exp();
    0.994 * length_mm * slender * slope * (rho_p / rho_t).sqrt() * speed
}

/// Penetrators at least this many times as long as wide are judged as long rods. (Full-calibre shot
/// and the cores of APCR are 3 to 4 long; Lanz and Odermatt measured rods from 11 on.)
const LONG_ROD: f64 = 8.0;
/// A penetrator that stretches at least this much before it breaks flows at its nose instead of
/// cracking (as the sim takes brittleness, see `Sim::new`).
const DUCTILE: f32 = 0.1;

/// A penetrator's width and working length, mm (as long as a cylinder of that width and mass),
/// its density, kg/m^3, and whether it is ductile.
fn rod_of(data: &GameData, def: &crate::data::ShellDef) -> (f64, f64, f64, bool) {
    let (d, m) = penetrator_of_def(data, def);
    let pen = def.legend.iter().find(|e| e.penetrator);
    let mat = pen
        .and_then(|e| data.material_id(&e.material))
        .map(|id| data.mat(id));
    let rho = mat.map_or(7850.0, |m| m.density as f64);
    let length = m / (rho * std::f64::consts::PI * 0.25 * (d * 1e-3).powi(2)) * 1e3;
    (d, length, rho, mat.is_some_and(|m| m.elongation >= DUCTILE))
}

/// Is it a long rod that wears away as it digs: slender, and tough enough to flow at its nose
/// instead of cracking? The sim gives such a rod its own contact (see `contact.rs`) and the
/// calibration Lanz and Odermatt's estimate, by this one rule.
pub fn is_long_rod(data: &GameData, def: &crate::data::ShellDef) -> bool {
    let (d, length, _, ductile) = rod_of(data, def);
    ductile && length >= LONG_ROD * d
}

/// RHA gone through head on at `v` m/s by the empirical formula for that kind of penetrator, mm:
/// De Marre's for those that stay whole, Lanz and Odermatt's for long rods.
pub fn empirical_mm(data: &GameData, shell: &str, v: f64) -> f64 {
    let def = data.shell(shell).expect("shell");
    let (d, length, rho, _) = rod_of(data, def);
    if !is_long_rod(data, def) {
        return demarre_mm(d, penetrator_of_def(data, def).1, v);
    }
    let rha = data.mat(data.material_id("rha").expect("rha"));
    let plate = (rha.density as f64, rha.hardness_bhn as f64);
    lanz_odermatt_mm((length, d, rho), plate, v, 0.0)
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

/// Plates up to this thick stand in the middle of the window.
const THICK_MM: f64 = 400.0;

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
        // (A plate as thick as a long rod goes through reaches further back, not toward the gun.)
        spec.setup.plates[0].center.x += 0.5 * (t_mm - THICK_MM).max(0.0);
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
