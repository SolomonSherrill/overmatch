//! Shells beyond plain AP and APCR: head-on calibration and what each is there for. Every test runs
//! at every resolution preset, like those in physics.rs.

use overmatch_core::calibration::{ballistic_limit, empirical_mm};
use overmatch_core::range::LENGTH_MM;
use overmatch_core::scenario::{ScenarioSpec, run_with};
use overmatch_core::{GameData, Gun, Resolution, ShotReport, SimParams};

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
    calibrated(&["apc", "apcbc"], 0.15);
}

/// The cap keeps the nose of the shot from breaking, on a hard face and on thick RHA hit fast: in every
/// case more often than not having one, and by far over all of them. (Not on a hard face of 100 mm at
/// 950 m/s: that breaks every nose of AP and APC, and at 4 mm cells of APCBC.)
#[test]
fn a_cap_saves_the_nose() {
    const CAPPED: [&str; 2] = ["apc", "apcbc"];
    let data = GameData::embedded();
    for res in presets() {
        let mut all = [0; 1 + CAPPED.len()];
        for (mat, mm, v) in [
            ("face_hardened", 80.0, 760.0),
            ("face_hardened", 80.0, 950.0),
            ("face_hardened", 100.0, 760.0),
            ("rha", 100.0, 950.0),
        ] {
            let of = |s: &str| broken(&series(&data, res, s, (mat, mm), v));
            let bare = of("ap");
            println!("{res:?}: {mm} mm of {mat} at {v} m/s broke {bare} noses of AP");
            all[0] += bare;
            for (n, shell) in CAPPED.into_iter().enumerate() {
                let capped = of(shell);
                println!("{res:?}: {mm} mm of {mat} at {v} m/s broke {capped} of {shell}");
                assert!(capped < bare, "{res:?}: {shell} {capped}, AP {bare}");
                all[1 + n] += capped;
            }
        }
        assert!(all[1..].iter().all(|n| 2 * n < all[0]), "{res:?}: {all:?}");
    }
}

/// Speed at which a shell fired by the standard gun arrives, m/s.
fn arrives(data: &GameData, shell: &str, range_m: f64) -> f64 {
    let shell = data.shell(shell).expect("shell");
    let mut gun = Gun {
        range_m,
        height_m: 2.0,
        aim_mm: 2000.0,
        aim_x_mm: 0.0,
        elevation_deg: 0.0,
    };
    gun.solve_aim(shell);
    gun.flight(shell).velocity.len()
}

/// The ballistic cap makes the blunt capped shot slippery again.
#[test]
fn a_ballistic_cap_keeps_the_speed_up() {
    let data = GameData::embedded();
    let [ap, apc, apcbc] = ["ap", "apc", "apcbc"].map(|s| {
        let v = arrives(&data, s, 1500.0);
        (v, v / data.shell(s).expect("shell").muzzle_velocity)
    });
    println!("left of the speed at 1500 m: AP {ap:.2?}, APC {apc:.2?}, APCBC {apcbc:.2?}");
    assert!(apcbc.0 > 1.05 * apc.0 && apcbc.1 > 1.05 * apc.1);
    assert!(ap.1 > apc.1, "a blunt cap costs speed");
}
