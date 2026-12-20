//! HE: plain high explosive. Its burst on the face pushes the plate as a body and throws its case;
//! the trends the roadmap asks for: it wrecks thin plate but not armor, a bigger burst breaches
//! more, and a thicker plate holds better.

use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::testing::{cross_check, par_map};
use overmatch_core::{GameData, Resolution, Sim, SimParams};

/// How tall a hole (mm) the shell's burst opens through a plate of `mm` RHA, head-on: the rows of
/// the plate open all the way through, 2 ms after it is fired.
fn hole(res: Resolution, shell: &str, mm: f64) -> f64 {
    let data = GameData::embedded();
    let v = data.shell(shell).expect("an HE shell").muzzle_velocity;
    let spec = ScenarioSpec::single_plate(res, "rha", mm, 0.0, shell, v);
    let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, spec.seed);
    sim.fire(&spec.fire_command());
    while sim.time < 2e-3 {
        sim.step();
    }
    let plate = &spec.setup.plates[0];
    let (c, g, cell) = (plate.center, &sim.grid, res.cell_mm as f64);
    let rows = (0.5 * plate.height_mm / cell) as i64 - 1;
    let n = (mm / cell).ceil() as i64;
    let open = (-rows..=rows).filter(|&r| {
        let y = c.y + r as f64 * cell;
        (0..n).all(|k| {
            let x = c.x - 0.5 * mm + (k as f64 + 0.5) * cell;
            g.cell_at(x, y).is_none_or(|(i, j)| g.mat[g.idx(i, j)] == 0)
        })
    });
    open.count() as f64 * cell
}

fn holes(res: Resolution, runs: Vec<(&'static str, f64)>) -> Vec<f64> {
    par_map(runs, |(s, mm)| hole(res, s, mm))
}

/// The 90 mm HE shell blows a hole through 6 mm of plate (a roof, a hull side of a light vehicle),
/// and none through 25 mm (armor).
#[test]
fn he_wrecks_thin_plate_but_not_armor() {
    for res in cross_check() {
        let h = holes(res, vec![("he_90", 6.0), ("he_90", 25.0)]);
        eprintln!(
            "{} mm cells: he_90 opens {:.0} mm of 6 mm plate, {:.0} mm of 25 mm",
            res.cell_mm, h[0], h[1]
        );
        assert!(
            h[0] > 50.0,
            "{} mm cells: {:.0} mm hole in 6 mm",
            res.cell_mm,
            h[0]
        );
        assert_eq!(h[1], 0.0, "{} mm cells: a hole through 25 mm", res.cell_mm);
    }
}

/// The more explosive in the shell, the bigger the hole it blows in the same thin plate: 37 mm
/// (0.04 kg of TNT), 75 mm (0.67 kg), 90 mm (0.95 kg).
#[test]
fn a_bigger_burst_breaches_more() {
    for res in cross_check() {
        let h = holes(res, vec![("he_37", 6.0), ("he_75", 6.0), ("he_90", 6.0)]);
        eprintln!(
            "{} mm cells: 6 mm plate, holes {h:?} mm (37, 75, 90 mm HE)",
            res.cell_mm
        );
        assert!(
            h[0] < h[1] && h[1] < h[2],
            "{} mm cells: {h:?}",
            res.cell_mm
        );
    }
}

/// The same burst opens less of a thicker plate.
#[test]
fn a_thicker_plate_holds_better_against_he() {
    for res in cross_check() {
        let h = holes(res, vec![("he_90", 4.0), ("he_90", 8.0), ("he_90", 16.0)]);
        eprintln!(
            "{} mm cells: he_90 holes {h:?} mm in 4, 8 and 16 mm",
            res.cell_mm
        );
        assert!(
            h[0] > h[1] && h[1] > h[2],
            "{} mm cells: {h:?}",
            res.cell_mm
        );
    }
}
