//! Shells beyond plain AP and APCR: head-on calibration and what each is there for. Every test runs
//! at every resolution preset, like those in physics.rs.

use overmatch_core::calibration::{ballistic_limit, empirical_mm};
use overmatch_core::range::LENGTH_MM;
use overmatch_core::scenario::{ScenarioSpec, run_with};
use overmatch_core::{GameData, Resolution, ShotReport, SimParams};

fn presets() -> Vec<Resolution> {
    let all = Resolution::PRESETS.iter();
    all.map(|&(_, cell_mm)| Resolution { cell_mm }).collect()
}

/// 0 degree limit at 75% and 100% of the muzzle velocity, against the empirical formula for that
/// kind of shell, at every preset.
fn calibrated(shells: &[&str], tolerance: f64) {
    let data = GameData::embedded();
    let params = SimParams::default();
    let mut off = Vec::new();
    for res in presets() {
        for &shell in shells {
            for f in [0.75, 1.0] {
                let v = f * data.shell(shell).expect("shell").muzzle_velocity;
                let formula = empirical_mm(&data, shell, v);
                let (lo, hi) = (0.5 * formula, 1.6 * formula);
                let mm = ballistic_limit(&data, &params, res, shell, v, lo, hi, 7);
                let err = mm / formula - 1.0;
                let cell = res.cell_mm;
                let line = format!(
                    "{shell} at {v:.0} m/s, {cell} mm cells: {mm:.1} mm, formula {formula:.1} ({:+.1}%)",
                    100.0 * err
                );
                println!("{line}");
                if err.abs() > tolerance {
                    off.push(line);
                }
            }
        }
    }
    assert!(off.is_empty(), "off by more than {tolerance}: {off:#?}");
}

const SHOTS: u64 = 12;

/// Shots at a plate that differ a little in yaw and aim.
fn series(
    data: &GameData,
    res: Resolution,
    shell: &str,
    (mat, mm): (&str, f64),
    v: f64,
) -> Vec<ShotReport> {
    let one = |k: u64| {
        let mut spec = ScenarioSpec::single_plate(res, mat, mm, 0.0, shell, v);
        spec.setup.plates[0].height_mm = LENGTH_MM.1;
        (spec.seed, spec.yaw_deg) = (1 + k, (k as f64 + 0.5) / SHOTS as f64 - 0.5);
        spec.aim.y += 8.0 * ((k * 5 % SHOTS) as f64 / SHOTS as f64 - 0.5);
        run_with(data, &SimParams::default(), &spec).0
    };
    (0..SHOTS).map(one).collect()
}

/// How many of them broke their nose (or worse).
fn broken(runs: &[ShotReport]) -> usize {
    let lost = |r: &&ShotReport| r.penetrator_mass_frac < 0.85;
    runs.iter().filter(lost).count()
}

#[test]
fn capped_shot_matches_demarre_head_on() {
    calibrated(&["apc"], 0.15);
}

/// The cap keeps the nose of the shot from breaking on a hard face: in every case more often than
/// not having one, and by far over all of them.
#[test]
fn a_cap_saves_the_nose_on_a_hard_face() {
    const CAPPED: [&str; 1] = ["apc"];
    let data = GameData::embedded();
    for res in presets() {
        let mut all = [0; 1 + CAPPED.len()];
        for (mm, v) in [(80.0, 760.0), (80.0, 950.0), (100.0, 760.0)] {
            let of = |s: &str| broken(&series(&data, res, s, ("face_hardened", mm), v));
            let bare = of("ap");
            println!("{res:?}: {mm} mm at {v} m/s broke {bare} noses of AP");
            all[0] += bare;
            for (n, shell) in CAPPED.into_iter().enumerate() {
                let capped = of(shell);
                println!("{res:?}: {mm} mm at {v} m/s broke {capped} noses of {shell}");
                assert!(capped < bare, "{res:?}: {shell} {capped}, AP {bare}");
                all[1 + n] += capped;
            }
        }
        assert!(all[1..].iter().all(|n| 2 * n < all[0]), "{res:?}: {all:?}");
    }
}
