//! Filler in loose pieces follows the rules of filler in a rack, with or without a working fuze:
//! a hard blow sets it off and a nudge does not; heat right through it and time beside a fire set
//! it off too. A round fired into a gun barrel never stays there whole.

use overmatch_core::data::GameData;
use overmatch_core::geom::V2;
use overmatch_core::range::PlateSpec;
use overmatch_core::tank::{Facing, TankSpec};
use overmatch_core::{EventKind, FireCommand, RangeSetup, Resolution, Sim, SimParams, SimPhase};

/// The cell sizes (Standard alone in the quick tier).
fn cells() -> Vec<f32> {
    overmatch_core::testing::cells()
}

/// The game's data, with an APHE round whose fuze is gone ("aphe_dud"): a shell whose base came
/// off, or one that never armed.
fn with_dud() -> GameData {
    let mut data = GameData::embedded();
    let mut dud = data.shell("aphe").unwrap().clone();
    dud.id = "aphe_dud".into();
    dud.fuze = None;
    data.shells.push(dud);
    data
}

fn world(data: &GameData, cell_mm: f32, plates: Vec<PlateSpec>) -> Sim {
    let setup = RangeSetup {
        terrain: Vec::new(),
        resolution: Resolution { cell_mm },
        plates,
        dummies: Vec::new(),
        tanks: Vec::new(),
    };
    Sim::new(data, SimParams::test_range(), &setup, 3)
}

/// Put a round at `at` with velocity `vel`, m/s, pointing to the right.
fn put(sim: &mut Sim, shell: &str, at: V2, vel: V2) {
    let cmd = FireCommand {
        shell: shell.into(),
        pos_mm: at,
        vel,
        yaw_deg: 0.0,
    };
    assert!(sim.fire(&cmd));
}

fn explosions(sim: &Sim) -> usize {
    sim.events
        .iter()
        .filter(|e| matches!(e.kind, EventKind::Explosion { .. }))
        .count()
}

/// Loose pieces with this much filler in them or more.
fn filled(sim: &Sim) -> usize {
    let filler = sim.data.material_id("explosive").unwrap();
    let least = sim.data.mat(filler).detonates.as_ref().unwrap().least_kg as f64;
    let kg = |b: &&overmatch_core::shell::Body| {
        b.cells
            .iter()
            .filter(|c| c.alive && c.mat == filler)
            .map(|c| c.mass)
            .sum::<f64>()
    };
    sim.bodies
        .iter()
        .filter(|b| b.alive && !b.exited && kg(b) >= least)
        .count()
}

fn run(sim: &mut Sim, seconds: f64) {
    let end = sim.time + seconds;
    while sim.time < end {
        sim.step();
    }
}

/// A round without a fuze, struck by an AP shot at `speed`: the run, for the tests below.
fn struck(cell: f32, speed: f64) -> Sim {
    let data = with_dud();
    let mut sim = world(&data, cell, Vec::new());
    put(
        &mut sim,
        "aphe_dud",
        V2::new(2000.0, 1500.0),
        V2::new(1e-3, 0.0),
    );
    put(&mut sim, "ap", V2::new(1500.0, 1500.0), V2::new(speed, 0.0));
    run(&mut sim, 0.02);
    sim
}

#[test]
fn a_round_without_a_fuze_struck_by_a_shot_goes_off() {
    for cell in cells() {
        for speed in [600.0, 800.0] {
            let sim = struck(cell, speed);
            assert_eq!(
                explosions(&sim),
                1,
                "{cell} mm, {speed} m/s: {:?}",
                sim.events
            );
            assert_eq!(filled(&sim), 0, "{cell} mm, {speed} m/s");
            assert!(sim.ledger.blast_j > 0.0, "{cell} mm, {speed} m/s");
        }
    }
}

/// A fired APHE that meets a loose piece on its way (a round lying about, rubble in a hole) is
/// set off by its own fuze, after its delay, as when it meets a plate: not by the blow.
#[test]
fn a_fuzed_round_waits_for_its_fuze() {
    let data = GameData::embedded();
    let delay = data.shell("aphe").unwrap().fuze.unwrap().delay_ms * 1e-3;
    for cell in cells() {
        for speed in [500.0, 760.0] {
            let mut sim = world(&data, cell, Vec::new());
            put(&mut sim, "ap", V2::new(2000.0, 1500.0), V2::new(1e-3, 0.0));
            put(
                &mut sim,
                "aphe",
                V2::new(1500.0, 1500.0),
                V2::new(speed, 0.0),
            );
            let mut met = None;
            while sim.time < 0.02 && explosions(&sim) == 0 {
                sim.step();
                met = met.or(sim.report.first_contact_s);
            }
            let met = met.unwrap_or_else(|| panic!("{cell} mm, {speed} m/s: they did not meet"));
            let went = sim
                .events
                .iter()
                .find(|e| matches!(e.kind, EventKind::Explosion { .. }));
            let went = went
                .unwrap_or_else(|| panic!("{cell} mm, {speed} m/s: it never went off"))
                .time;
            assert!(
                went >= met + 0.9 * delay,
                "{cell} mm, {speed} m/s: met at {met:.5} s, went off at {went:.5} s"
            );
        }
    }
}

#[test]
fn the_same_blow_goes_the_same_way() {
    for cell in cells() {
        let (a, b) = (struck(cell, 650.0), struck(cell, 650.0));
        assert_eq!(a.result_hash(), b.result_hash(), "{cell} mm");
    }
}

/// One round bumps into another at walking pace: nothing goes off.
#[test]
fn a_nudge_sets_nothing_off() {
    let data = with_dud();
    for cell in cells() {
        for speed in [1.0, 5.0] {
            let mut sim = world(&data, cell, Vec::new());
            put(
                &mut sim,
                "aphe_dud",
                V2::new(2000.0, 1500.0),
                V2::new(1e-3, 0.0),
            );
            put(
                &mut sim,
                "aphe_dud",
                V2::new(1650.0, 1500.0),
                V2::new(speed, 0.0),
            );
            run(&mut sim, 0.1);
            assert!(
                sim.report.first_contact_s.is_some(),
                "{cell} mm, {speed} m/s: they did not meet"
            );
            assert_eq!(explosions(&sim), 0, "{cell} mm, {speed} m/s");
            assert_eq!(filled(&sim), 2, "{cell} mm, {speed} m/s");
        }
    }
}

/// Filler heated right through, past where it goes off by itself.
#[test]
fn heat_sets_a_loose_round_off() {
    let data = with_dud();
    let filler = data.material_id("explosive").unwrap();
    let at = data.mat(filler).detonates.as_ref().unwrap().ignition_k;
    for cell in cells() {
        for (kelvin, goes) in [(at - 30.0, false), (at + 10.0, true)] {
            let mut sim = world(&data, cell, Vec::new());
            put(
                &mut sim,
                "aphe_dud",
                V2::new(2000.0, 1500.0),
                V2::new(1e-3, 0.0),
            );
            let b = sim.bodies.last_mut().unwrap();
            b.cells
                .iter_mut()
                .filter(|c| c.mat == filler)
                .for_each(|c| c.temp = kelvin);
            b.hot = true;
            run(&mut sim, 0.02);
            assert_eq!(explosions(&sim), goes as usize, "{cell} mm at {kelvin} K");
        }
    }
}

/// A round lying on burning fuel: it goes off after about as long beside the flames as filler in
/// a rack takes, not before.
#[test]
fn a_fire_sets_a_loose_round_off_in_time() {
    let data = with_dud();
    let filler = data.material_id("explosive").unwrap();
    let d = data.mat(filler).detonates.clone().unwrap();
    let (s, varies) = (d.beside_fire_s as f64, d.varies as f64);
    let (soonest, latest) = (s * (1.0 - varies), s * (1.0 + varies));
    let fuel = data.material_id("fuel").unwrap();
    for cell in cells() {
        let slab = PlateSpec {
            material: "fuel".into(),
            thickness_mm: 60.0,
            height_mm: 600.0,
            angle_deg: 90.0,
            center: V2::new(2000.0, 400.0),
        };
        let mut sim = world(&data, cell, vec![slab]);
        put(
            &mut sim,
            "aphe_dud",
            V2::new(2000.0, 480.0),
            V2::new(1e-3, 0.0),
        );
        run(&mut sim, 0.3);
        assert!(sim.phase() != SimPhase::Flight, "{cell} mm: still falling");
        // Light the fuel.
        let cells: Vec<usize> = sim
            .grid
            .solid_cells()
            .filter(|&k| sim.grid.mat[k] == fuel)
            .collect();
        assert!(!cells.is_empty());
        for k in cells {
            sim.grid.temp[k] = 900.0;
            let (i, j) = sim.grid.ij(k);
            sim.grid.heat_flag(i, j);
        }
        let lit = sim.time;
        run(&mut sim, 0.05);
        assert!(sim.fire.burning(), "{cell} mm: the fuel did not light");
        let mut went = None;
        while sim.time < lit + latest + 0.5 {
            sim.step();
            if explosions(&sim) > 0 {
                went = Some(sim.time - lit);
                break;
            }
        }
        let went = went.unwrap_or_else(|| panic!("{cell} mm: it never went off"));
        assert!(
            went >= soonest - 0.01,
            "{cell} mm: it went off after {went:.2} s"
        );
        // (The fuel takes a little while to burn up to it.)
        assert!(
            went <= latest + 0.1,
            "{cell} mm: it went off after {went:.2} s"
        );
        assert_eq!(filled(&sim), 0, "{cell} mm");
    }
}

/// APHE fired into the muzzle and the barrel of a gun: whatever is left of each round is never a
/// piece with its filler whole.
#[test]
fn a_round_in_a_barrel_is_never_left_whole() {
    let data = GameData::embedded();
    let tank = data.tank("sherman").unwrap();
    let b = tank
        .section(Facing::Front)
        .modules
        .iter()
        .find_map(|m| m.barrel.clone())
        .unwrap();
    let at = V2::new(7000.0, 100.0);
    for cell in cells() {
        let spec = TankSpec {
            tank: "sherman".into(),
            facing: Facing::Front,
            at,
            crew: Vec::new(),
        };
        let setup = RangeSetup {
            terrain: Vec::new(),
            resolution: Resolution { cell_mm: cell },
            plates: Vec::new(),
            dummies: Vec::new(),
            tanks: vec![spec],
        };
        let fresh = Sim::new(&data, SimParams::test_range(), &setup, 1);
        let (axis, muzzle) = (at + b.at, at + b.muzzle());
        for off in [0.0, 0.3, -0.45] {
            let mut sim = fresh.clone();
            let y = axis.y + off * b.outer;
            put(
                &mut sim,
                "aphe",
                V2::new(muzzle.x - 1500.0, y),
                V2::new(700.0, 0.0),
            );
            let end = sim.time + 2.0;
            while sim.time < end && sim.phase() != SimPhase::Idle {
                sim.step();
            }
            assert_eq!(
                filled(&sim),
                0,
                "{cell} mm, {off} of the barrel off its axis"
            );
        }
    }
}
