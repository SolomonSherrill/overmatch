//! HESH: the squash head. It does not go through armor; its pad goes off on the face and the shock
//! knocks a scab off the inside. The trends the plausibility targets ask for: it scabs a plate it
//! does not get through, and a gap in front of the plate (spaced armor) stops that.

use overmatch_core::range::PlateSpec;
use overmatch_core::scenario::{ScenarioSpec, finish};
use overmatch_core::testing::{cross_check, par_map};
use overmatch_core::{EventKind, GameData, Resolution, Sim, SimParams, V2};

const SHELL: &str = "hesh_105";
/// The armor plate, mm of RHA: thicker than the round's calibre.
const PLATE_MM: f64 = 120.0;

/// What a shot leaves of the plate: whether there is an open way through it along the line of fire,
/// and how many kg of the plate's own material lie or fly beyond its back face (loose pieces and
/// particles), with an optional plate of RHA `(mm, gap mm)` in front of it.
fn shot(res: Resolution, sheet: Option<(f64, f64)>, seed: u64) -> (bool, f64) {
    let data = GameData::embedded();
    let v = data.shell(SHELL).expect("hesh_105").muzzle_velocity;
    let mut spec = ScenarioSpec::single_plate(res, "rha", PLATE_MM, 0.0, SHELL, v);
    let c = spec.setup.plates[0].center;
    let face = c.x - 0.5 * PLATE_MM;
    if let Some((mm, gap)) = sheet {
        let mut plate: PlateSpec = spec.setup.plates[0].clone();
        plate.material = "rha".into();
        plate.thickness_mm = mm;
        plate.center = V2::new(face - gap - 0.5 * mm, c.y);
        spec.setup.plates.push(plate);
    }
    spec.seed = seed;
    let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, spec.seed);
    sim.fire(&spec.fire_command());
    finish(&mut sim, 2e-3);
    let rha = data.material_id("rha").unwrap();
    let back = c.x + 0.5 * PLATE_MM;
    let g = &sim.grid;
    let cell = res.cell_mm as f64;
    let n = (PLATE_MM / cell).round() as usize;
    let through = (0..n).all(|k| {
        let x = face + (k as f64 + 0.5) * cell;
        (-1..=1).any(|dy| {
            g.cell_at(x, c.y + dy as f64 * cell)
                .is_some_and(|(i, j)| g.mat[g.idx(i, j)] == 0)
        })
    });
    let debris: f64 = sim
        .debris
        .iter()
        .filter(|d| d.alive && d.mat == rha && d.x as f64 > back)
        .map(|d| d.mass as f64)
        .sum();
    let pieces: f64 = sim
        .bodies
        .iter()
        .filter(|b| b.alive && !b.primary && b.com_world().x > back)
        .flat_map(|b| b.cells.iter().filter(|q| q.alive && q.mat == rha))
        .map(|q| q.mass)
        .sum();
    (through, debris + pieces)
}

fn shots(res: Resolution, sheet: Option<(f64, f64)>) -> Vec<(bool, f64)> {
    par_map(vec![1, 2, 3], |s| shot(res, sheet, s))
}

/// Against a plate thicker than its calibre the round makes no hole through it, yet knocks
/// plate off its back face into whatever is behind.
#[test]
fn hesh_scabs_a_plate_it_does_not_get_through() {
    for res in cross_check() {
        for (through, kg) in shots(res, None) {
            eprintln!(
                "{} mm cells: through {through}, {kg:.2} kg off the back",
                res.cell_mm
            );
            assert!(!through, "{} mm cells: it went through", res.cell_mm);
            assert!(
                kg > 0.3,
                "{} mm cells: only {kg:.2} kg off the back",
                res.cell_mm
            );
        }
    }
}

/// With a 20 mm plate 50 mm in front, the head squashes and goes off on that: the shock cannot cross
/// the gap, so the armor behind sheds far less off its back (spaced armor against HESH).
#[test]
fn a_gap_stops_hesh_scabbing() {
    for res in cross_check() {
        let solid: f64 = shots(res, None).iter().map(|s| s.1).sum();
        let spaced: f64 = shots(res, Some((20.0, 50.0))).iter().map(|s| s.1).sum();
        eprintln!(
            "{} mm cells: {solid:.2} kg off the back of the bare plate, {spaced:.2} kg with a gap",
            res.cell_mm
        );
        assert!(
            spaced < 0.25 * solid,
            "{} mm cells: {spaced:.2} kg with the gap, {solid:.2} kg without",
            res.cell_mm
        );
    }
}

/// The soft nose and its putty squash onto the face as a pad that spreads out sideways, and only
/// then does the base fuze set it off: the pad is there for a good part of a millisecond's tenths,
/// grows the whole time, and is about twice the calibre across when it goes off.
#[test]
fn a_hesh_pad_spreads_before_it_goes_off() {
    for res in cross_check() {
        let data = GameData::embedded();
        let def = data.shell(SHELL).expect("hesh_105");
        let spec =
            ScenarioSpec::single_plate(res, "rha", PLATE_MM, 0.0, SHELL, def.muzzle_velocity);
        let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, spec.seed);
        sim.fire(&spec.fire_command());
        let cell = res.cell_mm as f64;
        // (When the pad was first there, and how wide it was at each step until it went off.)
        let mut widths: Vec<(f64, f64)> = Vec::new();
        while sim.time < 2e-3 {
            sim.step();
            if sim
                .events
                .iter()
                .any(|e| matches!(e.kind, EventKind::Explosion { .. }))
            {
                break;
            }
            let pads = sim.fuzes.pads_now(cell);
            if let Some(w) = pads.iter().map(|p| p.1).reduce(f64::max) {
                widths.push((sim.time, w));
            }
        }
        let (Some(&(t0, w0)), Some(&(t1, w1))) = (widths.first(), widths.last()) else {
            panic!("{} mm cells: no pad", res.cell_mm);
        };
        let mid = widths[widths.len() / 2].1;
        let us = (t1 - t0) * 1e6;
        let cal = w1 / def.caliber_mm;
        eprintln!(
            "{} mm cells: pad for {us:.0} us, {w0:.0} -> {mid:.0} -> {w1:.0} mm ({cal:.2} calibres)",
            res.cell_mm
        );
        assert!(
            us > 100.0,
            "{} mm cells: the pad lasted {us:.0} us",
            res.cell_mm
        );
        assert!(
            w0 < mid && mid < w1,
            "{} mm cells: it did not spread ({w0:.0}, {mid:.0}, {w1:.0} mm)",
            res.cell_mm
        );
        assert!(
            (1.5..3.0).contains(&cal),
            "{} mm cells: {cal:.2} calibres across when it went off",
            res.cell_mm
        );
    }
}
