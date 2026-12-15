//! Determinism, calibration and physics plausibility trends. Every test runs at every
//! resolution preset: the resolution changes the physics, so each one must hold up.

use overmatch_core::calibration::{ballistic_limit, demarre_mm, penetrator_of};
use overmatch_core::outcome::Outcome;
use overmatch_core::scenario::{ScenarioSpec, run_with};
use overmatch_core::{GameData, Resolution, Sim, SimParams};

fn presets() -> Vec<Resolution> {
    Resolution::PRESETS
        .iter()
        .map(|&(_, c)| Resolution { cell_mm: c })
        .collect()
}

fn shot(
    data: &GameData,
    res: Resolution,
    shell: &str,
    mat: &str,
    t: f64,
    angle: f64,
    v: f64,
) -> overmatch_core::ShotReport {
    let spec = ScenarioSpec::single_plate(res, mat, t, angle, shell, v);
    run_with(data, &SimParams::default(), &spec).0
}

#[test]
fn determinism_same_inputs_same_hash() {
    let data = GameData::embedded();
    for res in presets() {
        let mut spec = ScenarioSpec::single_plate(res, "rha", 60.0, 30.0, "ap", 760.0);
        spec.settle_s = 0.0003;
        let (r1, s1) = run_with(&data, &SimParams::default(), &spec);
        let (r2, s2) = run_with(&data, &SimParams::default(), &spec);
        assert_eq!(s1.state_hash(), s2.state_hash(), "{res:?}");
        assert_eq!(r1, r2);
    }
}

#[test]
fn determinism_independent_of_frame_chopping() {
    // The game advances the sim by display time each frame; however the frames chop
    // it, the sequence of steps (and so the state) must be identical.
    let data = GameData::embedded();
    let spec = ScenarioSpec::single_plate(Resolution::DEFAULT, "rha", 50.0, 20.0, "apcr", 900.0);
    let mut a = Sim::new(&data, SimParams::default(), &spec.setup, 7);
    let mut b = Sim::new(&data, SimParams::default(), &spec.setup, 7);
    a.fire(&spec.fire_command());
    b.fire(&spec.fire_command());
    for _ in 0..3000 {
        a.step();
    }
    let mut frame = 0.0;
    let mut k = 0u64;
    while b.steps < 3000 {
        k += 1;
        frame += [3e-6, 17e-6, 1e-7, 40e-6][(k % 4) as usize];
        b.advance_to(frame, (3000 - b.steps) as usize);
    }
    assert_eq!(a.steps, b.steps);
    assert_eq!(a.state_hash(), b.state_hash());
}

/// Calibration: 0 degree ballistic limit vs De Marre within +-15% for every shell,
/// two velocities each, at every resolution preset.
#[test]
fn calibration_matches_demarre_at_normal_incidence() {
    const TOL: f64 = 0.15;
    let data = GameData::embedded();
    let params = SimParams::default();
    let mut failures = Vec::new();
    for res in presets() {
        for shell in ["ap", "apcr"] {
            let (d, m) = penetrator_of(&data, shell);
            let mv = data.shell(shell).unwrap().muzzle_velocity;
            for f in [0.75, 1.0] {
                let v = mv * f;
                let reference = demarre_mm(d, m, v);
                let lim = ballistic_limit(
                    &data,
                    &params,
                    res,
                    shell,
                    v,
                    reference * 0.5,
                    reference * 1.6,
                    7,
                );
                let err = lim / reference - 1.0;
                println!(
                    "{shell} {v:.0} m/s @ {} mm: sim {lim:.1} mm vs De Marre {reference:.1} mm ({:+.1}%)",
                    res.cell_mm,
                    err * 100.0
                );
                if err.abs() > TOL {
                    failures.push(format!(
                        "{shell} {v:.0} @{}mm: {:+.1}%",
                        res.cell_mm,
                        err * 100.0
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "outside +-15%: {failures:?}");
}

#[test]
fn more_thickness_less_residual_velocity() {
    let data = GameData::embedded();
    for res in presets() {
        let v: Vec<f64> = [20.0, 40.0, 60.0]
            .iter()
            .map(|&t| {
                let r = shot(&data, res, "ap", "rha", t, 0.0, 760.0);
                assert_eq!(r.outcome, Some(Outcome::Penetrated), "{t} mm @ {res:?}");
                r.residual_velocity
            })
            .collect();
        assert!(v[0] > v[1] && v[1] > v[2], "{res:?}: {v:?}");
    }
}

#[test]
fn steeper_angle_longer_path() {
    let data = GameData::embedded();
    for res in presets() {
        let p: Vec<f64> = [0.0, 30.0, 50.0]
            .iter()
            .map(|&a| shot(&data, res, "ap", "rha", 30.0, a, 760.0).path_mm)
            .collect();
        assert!(p[0] < p[1] && p[1] < p[2], "{res:?}: {p:?}");
    }
}

#[test]
fn steeper_angle_more_ricochets() {
    let data = GameData::embedded();
    for res in presets() {
        let count = |angle: f64| -> usize {
            (0..4)
                .filter(|&k| {
                    let mut spec = ScenarioSpec::single_plate(res, "rha", 40.0, angle, "ap", 760.0);
                    spec.yaw_deg = k as f64 * 0.7 - 1.0;
                    spec.aim.y += k as f64 * 3.0;
                    spec.seed = k;
                    run_with(&data, &SimParams::default(), &spec).0.outcome
                        == Some(Outcome::Ricochet)
                })
                .count()
        };
        let (a, b, c) = (count(20.0), count(60.0), count(80.0));
        assert!(a <= b && b <= c && c > a, "{res:?}: ricochets {a} {b} {c}");
    }
}

#[test]
fn overmatch_reduces_angle_effects() {
    // Same thin plate, same velocity: a full-calibre shot much larger than the plate
    // keeps more of its velocity at 60 degrees than a small-calibre copy of itself.
    let mut data = GameData::embedded();
    let mut small = data.shell("ap").unwrap().clone();
    let k = 20.0 / small.caliber_mm;
    small.id = "ap_small".into();
    small.caliber_mm *= k;
    small.length_mm *= k;
    small.mass_kg *= k * k * k;
    data.shells.push(small);
    for res in presets() {
        let keep = |shell: &str| -> f64 {
            let r0 = shot(&data, res, shell, "rha", 15.0, 0.0, 760.0);
            let r60 = shot(&data, res, shell, "rha", 15.0, 60.0, 760.0);
            let v0 = if r0.outcome == Some(Outcome::Penetrated) {
                r0.residual_velocity
            } else {
                0.0
            };
            let v60 = if r60.outcome == Some(Outcome::Penetrated) {
                r60.residual_velocity
            } else {
                0.0
            };
            v60 / v0.max(1.0)
        };
        let big = keep("ap");
        let small = keep("ap_small");
        assert!(
            big > small,
            "{res:?}: big keeps {big:.2}, small keeps {small:.2}"
        );
    }
}

#[test]
fn harder_shells_shatter_less() {
    let base = GameData::embedded();
    for res in presets() {
        let frac: Vec<f64> = [(350.0, 1100.0), (550.0, 1700.0), (700.0, 2300.0)]
            .iter()
            .map(|&(bhn, y)| {
                let mut data = base.clone();
                let id = data.material_id("ap_steel").unwrap();
                let m = &mut data.materials[id as usize - 1];
                m.hardness_bhn = bhn;
                m.yield_mpa = y;
                shot(&data, res, "ap", "hhs", 60.0, 0.0, 950.0).penetrator_mass_frac
            })
            .collect();
        assert!(
            frac[0] <= frac[1] && frac[1] <= frac[2] && frac[2] > frac[0],
            "{res:?}: {frac:?}"
        );
    }
}

/// The shell's cell layout wears during contact: during a long contact (AP into
/// 120 mm RHA at 0 degrees) the shell loses cells in several separate substeps, never
/// gains any, and starts losing them well before the contact ends.
#[test]
fn shell_wears_progressively_during_contact() {
    let data = GameData::embedded();
    for res in presets() {
        let spec = ScenarioSpec::single_plate(res, "rha", 120.0, 0.0, "ap", 760.0);
        let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, spec.seed);
        sim.fire(&spec.fire_command());
        let alive = |s: &Sim| s.bodies.iter().find(|b| b.primary).map(|b| b.alive_cells()).unwrap_or(0);
        let mut prev = alive(&sim);
        let (mut t0, mut t1) = (None, 0.0);
        let mut drops = Vec::new();
        for _ in 0..2_000_000 {
            sim.step();
            let n = alive(&sim);
            assert!(n <= prev, "{res:?}: cell count rose from {prev} to {n} at {:.1} us", sim.time * 1e6);
            let in_contact = sim.bodies.iter().any(|b| b.primary && b.in_contact);
            if in_contact {
                t0.get_or_insert(sim.time);
                t1 = sim.time;
            }
            if n < prev {
                drops.push(sim.time);
            }
            prev = n;
            if sim.report.outcome.is_some() && !in_contact {
                break;
            }
        }
        let t0 = t0.expect("contact");
        println!("{res:?}: {} separate cell losses, first at {:.0}% of the contact", drops.len(), (drops.first().copied().unwrap_or(t1) - t0) / (t1 - t0) * 100.0);
        assert!(drops.len() >= 3, "{res:?}: only {} cell-loss substeps", drops.len());
        assert!(drops[0] < t0 + 0.6 * (t1 - t0), "{res:?}: wear starts too late");
    }
}
