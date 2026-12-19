//! Fire and explosions: what sets what alight, and what a charge does.

use overmatch_core::crew::{Cut, DummySpec};
use overmatch_core::data::{AIR, GameData};
use overmatch_core::debris::DebrisKind;
use overmatch_core::geom::V2;
use overmatch_core::session::Session;
use overmatch_core::setup::DirectShot;
use overmatch_core::tank::{Facing, ModuleKind, TankSpec};
use overmatch_core::{EventKind, Outcome, PlateSpec, RangeSetup, Resolution, Sim, SimParams};

/// The cell sizes (Standard alone in the quick tier).
fn cells() -> Vec<f32> {
    overmatch_core::testing::cells()
}

fn block(material: &str, x: f64, thickness_mm: f64) -> PlateSpec {
    PlateSpec {
        material: material.into(),
        thickness_mm,
        height_mm: 240.0,
        angle_deg: 0.0,
        center: V2::new(x, 400.0),
    }
}

fn dummy(x: f64) -> DummySpec {
    DummySpec {
        role: "loader".into(),
        pose: "standing".into(),
        cut: Cut::SideOn,
        at: V2::new(x, 20.0),
    }
}

fn world(cell_mm: f32, plates: Vec<PlateSpec>, dummies: Vec<DummySpec>) -> Sim {
    let setup = RangeSetup {
        terrain: Vec::new(),
        resolution: Resolution { cell_mm },
        plates,
        dummies,
        tanks: Vec::new(),
    };
    Sim::new(&GameData::embedded(), SimParams::test_range(), &setup, 1)
}

fn mat(sim: &Sim, id: &str) -> u8 {
    sim.data.material_id(id).unwrap()
}

/// The cell this far along the middle of the blocks.
fn at(sim: &Sim, x: f64) -> usize {
    let (i, j) = sim.grid.cell_at(x, 400.0).unwrap();
    sim.grid.idx(i, j)
}

fn run(sim: &mut Sim, seconds: f64) {
    let end = sim.time + seconds;
    while sim.time < end {
        sim.step();
    }
}

fn exploded(sim: &Sim) -> bool {
    let mut e = sim.events.iter();
    e.any(|e| matches!(e.kind, EventKind::Explosion { .. }))
}

/// A cold steel fragment with this much energy, flying at the middle of the first block.
fn fragment(sim: &mut Sim, joules: f64, kelvin: f32) {
    let kg = 0.01;
    let at = V2::new(sim.plates[0].center.x - 150.0, 400.0);
    let v = V2::new((2.0 * joules / kg).sqrt(), 0.0);
    let rha = mat(sim, "rha");
    sim.spawn_debris(at, v, kg as f32, rha, kelvin, DebrisKind::Spall);
}

#[test]
fn a_hard_enough_fragment_lights_propellant() {
    for cell in cells() {
        for (joules, burns) in [(80.0, false), (130.0, false), (200.0, true), (500.0, true)] {
            let mut sim = world(cell, vec![block("propellant", 800.0, 160.0)], Vec::new());
            fragment(&mut sim, joules, 293.0);
            run(&mut sim, 5e-3);
            assert_eq!(sim.on_fire(), burns, "{joules} J at {cell} mm");
        }
    }
}

#[test]
fn hot_enough_propellant_burns_with_no_hit() {
    for cell in cells() {
        for (kelvin, burns) in [(430.0, false), (445.0, true)] {
            let mut sim = world(cell, vec![block("propellant", 800.0, 160.0)], Vec::new());
            let (i, j) = sim.grid.cell_at(800.0, 400.0).unwrap();
            let k = sim.grid.idx(i, j);
            sim.grid.temp[k] = kelvin;
            sim.grid.heat_flag(i, j);
            run(&mut sim, 2e-3);
            assert_eq!(sim.on_fire(), burns, "{kelvin} K at {cell} mm");
        }
    }
}

/// How long a rack burns does not depend on the cell size, and nothing of it is left.
#[test]
fn propellant_burns_for_a_while_and_is_gone() {
    let mut times = Vec::new();
    for cell in cells() {
        let mut sim = world(cell, vec![block("propellant", 800.0, 240.0)], Vec::new());
        let (i, j) = sim.grid.cell_at(690.0, 400.0).unwrap();
        sim.ignite(sim.grid.idx(i, j));
        while sim.on_fire() {
            sim.step();
            assert!(sim.time < 2.0, "{cell} mm: still burning");
        }
        let left = (0..sim.grid.h * sim.grid.stride()).filter(|&k| sim.grid.mat[k] != AIR);
        assert!(left.count() < 10, "{cell} mm");
        times.push(sim.time);
    }
    println!("{times:?}");
    for t in &times {
        assert!((0.3..1.0).contains(t), "{times:?}");
        // (Against Standard, the last.)
        assert!((t / times[times.len() - 1] - 1.0).abs() < 0.25, "{times:?}");
    }
}

/// A wall next to a fire gets about as much heat whatever the cell size.
#[test]
fn a_fire_heats_a_wall_alike_at_every_cell_size() {
    let heat = |cell: f32| {
        let plates = vec![block("propellant", 800.0, 80.0), block("rha", 864.0, 48.0)];
        let mut sim = world(cell, plates, Vec::new());
        let (i, j) = sim.grid.cell_at(780.0, 400.0).unwrap();
        sim.ignite(sim.grid.idx(i, j));
        while sim.on_fire() && sim.time < 2.0 {
            sim.step();
        }
        let rha = mat(&sim, "rha");
        let steel = (0..sim.grid.h * sim.grid.stride()).filter(|&k| sim.grid.mat[k] == rha);
        let kelvin: f64 = steel.map(|k| sim.grid.temp[k] as f64 - 293.0).sum();
        kelvin * (cell as f64).powi(2)
    };
    let all = cells().into_iter().map(heat).collect::<Vec<_>>();
    println!("{all:.0?}");
    let lo = all.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = all.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    assert!(lo > 0.0 && hi / lo < 1.6, "{all:.0?}");
}

/// A fire lets the sim take longer steps with slow loose pieces. They still cannot get into
/// what is solid.
#[test]
fn loose_pieces_stay_out_of_plates_while_something_burns() {
    for cell in cells() {
        for (wall, speed) in [(10.0, 24.0), (10.0, 8.0), (20.0, 24.0)] {
            let plates = vec![
                block("rha", 800.0, 40.0),
                block("mild_steel", 900.0, wall),
                block("fuel", 2900.0, 80.0),
            ];
            let mut sim = world(cell, plates, Vec::new());
            let of = |sim: &Sim, n: u16| -> Vec<usize> {
                let cells = 0..sim.grid.h * sim.grid.stride();
                let mine = cells.filter(|&k| sim.grid.owner[k] == n && sim.grid.mat[k] != AIR);
                mine.collect()
            };
            let plate = of(&sim, sim.grid.owner[at(&sim, 800.0)]);
            sim.cells_to_chunk(&plate, false, V2::new(speed, 0.0));
            let (i, j) = sim.grid.cell_at(2900.0, 400.0).unwrap();
            sim.ignite(sim.grid.idx(i, j));
            let face = 900.0 - 0.5 * wall;
            let mut most = f64::MIN;
            while sim.time < 0.03 {
                sim.step();
                for b in sim.bodies.iter().filter(|b| b.alive) {
                    let cells = b.cells.iter().filter(|c| c.alive);
                    let x = cells.map(|c| b.cell_world(c).x).fold(f64::MIN, f64::max);
                    most = most.max(x - face);
                }
            }
            assert!(sim.on_fire());
            assert!(
                most > -10.0 && most < cell as f64,
                "{cell} mm, {wall} mm wall, {speed} m/s: {most:.1} mm past its face"
            );
        }
    }
}

/// The same for what is left of a shell, with the outcome of the shot decided.
#[test]
fn spent_shells_stay_out_of_plates_while_something_burns() {
    let deep = |cell: f32, speed: f64, yaw_deg: f64, fire: bool| {
        let plates = vec![block("rha", 900.0, 40.0), block("fuel", 2900.0, 80.0)];
        let mut sim = world(cell, plates, Vec::new());
        let shot = DirectShot {
            velocity: speed,
            direction_deg: 0.0,
            yaw_deg,
            aim: V2::new(880.0, 400.0),
        };
        let mut cmd = shot.fire_command("apcr");
        cmd.pos_mm.x = 700.0;
        sim.fire(&cmd);
        sim.report.outcome = Some(Outcome::Stopped);
        if fire {
            sim.ignite(at(&sim, 2900.0));
        }
        let mut most = f64::MIN;
        while sim.time < 0.02 {
            sim.step();
            for b in sim.bodies.iter().filter(|b| b.alive) {
                let cells = b.cells.iter().filter(|c| c.alive);
                let x = cells.map(|c| b.cell_world(c).x).fold(f64::MIN, f64::max);
                most = most.max(x - 880.0);
            }
        }
        most
    };
    for cell in cells() {
        for (speed, yaw) in [(24.0, 0.0), (12.0, 0.0), (24.0, 20.0)] {
            let (calm, fire) = (deep(cell, speed, yaw, false), deep(cell, speed, yaw, true));
            println!("{cell} mm, {speed} m/s, {yaw} deg: {calm:.1} mm deep, {fire:.1} in a fire");
            assert!(calm > -50.0 && fire < calm.max(0.0) + cell as f64);
        }
    }
}

#[test]
fn diesel_never_burns_from_a_blow_alone() {
    for cell in cells() {
        // The fastest shell right into it, and then fragments as fast as any.
        let mut sim = world(cell, vec![block("fuel", 900.0, 300.0)], Vec::new());
        let shot = DirectShot {
            velocity: 1400.0,
            direction_deg: 0.0,
            yaw_deg: 0.0,
            aim: V2::new(900.0, 400.0),
        };
        sim.fire(&shot.fire_command("apcr"));
        for n in 0..5 {
            run(&mut sim, 1e-3);
            assert!(!sim.on_fire(), "{cell} mm: alight after {n} ms");
            fragment(&mut sim, 20_000.0, 293.0);
        }
        run(&mut sim, 5e-3);
        assert!(!sim.on_fire(), "{cell} mm");
        assert!(sim.report.cells_destroyed > 0, "{cell} mm: nothing hit it");
    }
}

#[test]
fn diesel_burns_from_fire_and_never_goes_off() {
    for cell in cells() {
        // A burning charge next to it.
        let both = vec![block("propellant", 800.0, 80.0), block("fuel", 880.0, 80.0)];
        let mut sim = world(cell, both, Vec::new());
        let (i, j) = sim.grid.cell_at(820.0, 400.0).unwrap();
        sim.ignite(sim.grid.idx(i, j));
        let fuel = mat(&sim, "fuel");
        let lit = |s: &Sim| {
            let mut e = s.events.iter();
            e.any(|e| matches!(e.kind, EventKind::Ignited { material, .. } if material == fuel))
        };
        run(&mut sim, 0.3);
        assert!(lit(&sim), "{cell} mm: the fire did not pass over");
        run(&mut sim, 3.0);
        assert!(!exploded(&sim), "{cell} mm");

        // A hot fragment, far too slow to do it by its blow.
        let mut sim = world(cell, vec![block("fuel", 800.0, 160.0)], Vec::new());
        fragment(&mut sim, 40.0, 1200.0);
        run(&mut sim, 8e-3);
        assert!(lit(&sim), "{cell} mm: a glowing fragment did nothing");
        run(&mut sim, 1.0);
        assert!(!exploded(&sim), "{cell} mm");
    }
}

/// Petrol lights far more easily than diesel: a warm fragment, slow and with little heat in it,
/// sets petrol alight and not diesel.
#[test]
fn petrol_lights_from_a_fragment_that_does_not_light_diesel() {
    for cell in cells() {
        for (fuel, lights) in [("fuel", false), ("petrol", true)] {
            let mut sim = world(cell, vec![block(fuel, 800.0, 160.0)], Vec::new());
            fragment(&mut sim, 40.0, 480.0);
            run(&mut sim, 8e-3);
            assert_eq!(sim.on_fire(), lights, "{fuel} at {cell} mm");
        }
    }
}

/// Petrol burns faster and hotter than diesel, and never goes off: not from fire, not from the
/// hardest blow while it burns.
#[test]
fn petrol_burns_fast_and_hot_and_never_goes_off() {
    for cell in cells() {
        let burn = |fuel: &str| {
            let mut sim = world(cell, vec![block(fuel, 800.0, 160.0)], Vec::new());
            let (i, j) = sim.grid.cell_at(800.0, 400.0).unwrap();
            sim.ignite(sim.grid.idx(i, j));
            let m = mat(&sim, fuel);
            // (The block's cells, found once: the grid is the whole range.)
            let (lo, hi) = (
                sim.grid.cell_at(700.0, 260.0).unwrap(),
                sim.grid.cell_at(900.0, 540.0).unwrap(),
            );
            let block: Vec<usize> = (lo.1..=hi.1)
                .flat_map(|j| (lo.0..=hi.0).map(move |i| (i, j)))
                .map(|(i, j)| sim.grid.idx(i, j))
                .collect();
            let mut hottest = 0.0f32;
            let mut shot = false;
            while sim.on_fire() && sim.time < 20.0 {
                sim.step();
                let mine = block
                    .iter()
                    .filter(|&&k| sim.grid.mat[k] == m)
                    .map(|&k| sim.grid.temp[k]);
                hottest = mine.fold(hottest, f32::max);
                // (Then the fastest shell into it while it burns.)
                if !shot && sim.time > 0.05 {
                    let shell = DirectShot {
                        velocity: 1400.0,
                        direction_deg: 0.0,
                        yaw_deg: 0.0,
                        aim: V2::new(800.0, 400.0),
                    };
                    sim.fire(&shell.fire_command("apcr"));
                    shot = true;
                }
            }
            assert!(!sim.on_fire(), "{fuel} at {cell} mm: still burning");
            assert!(!exploded(&sim), "{fuel} at {cell} mm: went off");
            (sim.time, hottest)
        };
        let (diesel, petrol) = (burn("fuel"), burn("petrol"));
        println!("{cell} mm: diesel {diesel:?}, petrol {petrol:?}");
        assert!(
            petrol.0 < diesel.0,
            "{cell} mm: petrol {petrol:?}, diesel {diesel:?}"
        );
        assert!(
            petrol.1 > diesel.1,
            "{cell} mm: petrol {petrol:?}, diesel {diesel:?}"
        );
    }
}

#[test]
fn filler_goes_off_from_a_blow_heat_or_a_long_fire() {
    for cell in cells() {
        let filler = || vec![block("explosive", 800.0, 80.0)];
        for (joules, bang) in [(1000.0, false), (4000.0, true)] {
            let mut sim = world(cell, filler(), Vec::new());
            fragment(&mut sim, joules, 293.0);
            run(&mut sim, 3e-3);
            assert_eq!(exploded(&sim), bang, "{joules} J at {cell} mm");
        }
        let mut sim = world(cell, filler(), Vec::new());
        let (i, j) = sim.grid.cell_at(800.0, 400.0).unwrap();
        let k = sim.grid.idx(i, j);
        sim.grid.temp[k] = 478.0;
        sim.grid.heat_flag(i, j);
        run(&mut sim, 1e-3);
        assert!(exploded(&sim), "{cell} mm: hot enough");
        // A fire beside it takes seconds: a powder fire, over in a fraction of one, does not set
        // it off; a fuel fire, burning for seconds, does.
        for (fuel, bang) in [("propellant", false), ("fuel", true)] {
            let both = vec![block(fuel, 800.0, 80.0), block("explosive", 880.0, 80.0)];
            let mut sim = world(cell, both, Vec::new());
            let (i, j) = sim.grid.cell_at(838.0 - 0.5 * cell as f64, 400.0).unwrap();
            sim.ignite(sim.grid.idx(i, j));
            // (2 s, less a quarter at most.)
            run(&mut sim, 1.4);
            assert!(!exploded(&sim), "{cell} mm, {fuel}: too soon");
            run(&mut sim, 3.6);
            assert_eq!(exploded(&sim), bang, "{cell} mm, {fuel}");
        }
    }
}

/// Cells a dummy has lost, mm^2.
fn lost(sim: &Sim, k: usize) -> f64 {
    sim.crew.dummies[k].parts.iter().map(|p| p.lost.all).sum()
}

/// A charge at chest height, a dummy that begins `away` to its right (a loader holds an arm out in
/// front), perhaps a plate between them.
fn blast_at_dummy(cell: f32, away: f64, wall: Option<f64>) -> f64 {
    let x = 1500.0;
    let reach = 2000.0
        - world(cell, Vec::new(), vec![dummy(2000.0)])
            .crew
            .bounds(0)
            .0
            .x;
    let mut sim = world(cell, Vec::new(), vec![dummy(x + away + reach)]);
    if let Some(mm) = wall {
        let plate = PlateSpec {
            material: "rha".into(),
            thickness_mm: mm,
            height_mm: 2400.0,
            angle_deg: 0.0,
            center: V2::new(x + 0.5 * away, 1208.0),
        };
        sim.set_plate(0, Some(plate));
    }
    let explosive = mat(&sim, "explosive");
    sim.explode(V2::new(x, 1200.0), 0.1, explosive, &[]);
    run(&mut sim, 10e-3);
    lost(&sim, 0)
}

#[test]
fn a_blast_hurts_less_further_away_and_behind_a_wall() {
    for cell in cells() {
        let near = blast_at_dummy(cell, 500.0, None);
        let far = blast_at_dummy(cell, 1500.0, None);
        let behind = blast_at_dummy(cell, 500.0, Some(50.0));
        println!("{cell} mm: {near:.0} mm^2 at 0.5 m, {far:.0} at 1.5 m, {behind:.0} behind 50 mm");
        assert!(near > 1.5 * far, "{cell} mm: {near} and {far}");
        assert!(
            near > 0.0 && behind < 0.5 * near,
            "{cell} mm: {near} and {behind}"
        );
    }
}

/// Energy of everything that moves, and of the waves, J.
fn motion_j(sim: &Sim) -> f64 {
    let cell_m3 = (sim.cell_mm * 1e-3).powi(2) * overmatch_core::params::SLICE_MM * 1e-3;
    let waves: f64 = sim
        .grid
        .solid_cells()
        .map(|k| {
            let (i, j) = sim.grid.ij(k);
            let p = sim.prop(sim.grid.mat[k]);
            let (vx, vy) = sim.grid.cell_vel(i, j);
            let v2 = (vx * vx + vy * vy) as f64;
            let mpa = sim.grid.p[k] as f64;
            (0.5 * p.rho as f64 * v2 + 0.5 * mpa * mpa / p.bulk_mpa as f64 * 1e6)
                * cell_m3
                * sim.grid.cover[k] as f64
        })
        .sum();
    let particles: f64 = sim
        .debris
        .iter()
        .filter(|d| d.alive)
        .map(|d| 0.5 * (d.mass * d.speed() * d.speed()) as f64)
        .sum();
    waves + particles + sim.kinetic_energy_j()
}

#[test]
fn a_blast_gives_no_more_than_the_charge_has() {
    for cell in cells() {
        for kg in [0.02, 0.2, 1.0] {
            // A charge between a wall and a weak block, with loose steel, particles and a dummy
            // round it.
            let plates = vec![
                block("rha", 1500.0, 30.0),
                block("propellant", 2300.0, 80.0),
            ];
            let mut sim = world(cell, plates, vec![dummy(2900.0)]);
            let at = V2::new(1900.0, 420.0);
            sim.add_block(at + V2::new(60.0, 60.0), 6, 4, "rha", V2::ZERO);
            sim.add_block(at + V2::new(-80.0, 150.0), 5, 5, "mild_steel", V2::ZERO);
            let rha = mat(&sim, "rha");
            for n in 0..200 {
                let p = at + V2::from_angle(n as f64 * 0.7) * (40.0 + 2.0 * n as f64);
                sim.spawn_debris(p, V2::ZERO, 0.002, rha, 293.0, DebrisKind::Spall);
            }
            let before = motion_j(&sim);
            let explosive = mat(&sim, "explosive");
            let blast = sim.explode(at, kg, explosive, &[]);
            let charge = kg * 4.2e6;
            assert!((blast.energy_j / charge - 1.0).abs() < 1e-3);
            let (told, seen) = (blast.motion_j(), motion_j(&sim) - before);
            println!(
                "{cell} mm, {kg} kg: {charge:.0} J, {told:.0} told ({blast:?}), {seen:.0} seen"
            );
            assert!(
                told > 0.0 && told < charge,
                "{cell} mm, {kg} kg: {told} of {charge}"
            );
            // (What the dummy has got shows once the ragdoll moves.)
            let seen = seen + blast.crew_j;
            assert!(seen < charge, "{cell} mm, {kg} kg: {seen} of {charge}");
            for (what, j) in [
                ("cells", blast.cells_j),
                ("bodies", blast.bodies_j),
                ("particles", blast.debris_j),
                ("dummy", blast.crew_j),
            ] {
                assert!(j > 0.0, "{cell} mm, {kg} kg: nothing for the {what}");
            }
        }
    }
}

/// A case takes its share of the energy, and flies.
#[test]
fn a_case_flies_apart() {
    let mut sim = world(4.0, Vec::new(), Vec::new());
    let (explosive, steel) = (mat(&sim, "explosive"), mat(&sim, "rha"));
    let at = V2::new(1500.0, 800.0);
    let case: Vec<_> = (0..40)
        .map(|n| overmatch_core::Casing {
            at: at + V2::from_angle(n as f64 * std::f64::consts::TAU / 40.0) * 35.0,
            mat: steel,
            kg: 0.05,
            vel: V2::ZERO,
        })
        .collect();
    let blast = sim.explode(at, 0.2, explosive, &case);
    assert!(blast.casing_j > 0.3 * blast.energy_j && blast.casing_j < 0.7 * blast.energy_j);
    let flying: Vec<f32> = sim.debris.iter().map(|d| d.speed()).collect();
    assert!(flying.len() >= 40);
    // 10 times as much steel as filler: about 750 m/s by Gurney.
    assert!(
        flying.iter().all(|v| (600.0..900.0).contains(v)),
        "{flying:?}"
    );
    assert_eq!(sim.report.debris_guard_trips, 0);
}

/// The Panzer IV with its crew, and a shell on its way into the ammo rack.
fn rack_shot(cell_mm: f32, seed: u64) -> Session {
    let data = GameData::embedded();
    let section = &data.tank("hartmann").unwrap().front;
    let at = V2::new(3000.0, 8.0);
    let mut racks = section.modules.iter();
    let rack = racks.find(|m| m.kind == ModuleKind::AmmoRack).unwrap();
    let (lo, hi) = rack.shape.bbox();
    let setup = RangeSetup {
        terrain: Vec::new(),
        resolution: Resolution { cell_mm },
        plates: Vec::new(),
        dummies: section.dummies(Facing::Front, at),
        tanks: vec![TankSpec {
            tank: "hartmann".into(),
            facing: Facing::Front,
            at,
            crew: Vec::new(),
        }],
    };
    let mut s = Session::new(&data, SimParams::test_range(), &setup, seed);
    let shot = DirectShot {
        // (Uncapped AP much faster than this shatters on the front plate at 2 mm.)
        velocity: 1000.0,
        direction_deg: 0.0,
        yaw_deg: 0.0,
        // (At a round, not between two: 100 mm above the rack's floor, low through the nose under
        // the gearbox and clear of the joint of the nose and belly plates in front of it.)
        aim: V2::new((lo.x + hi.x) * 0.5, lo.y + 100.0) + at,
    };
    let mut cmd = shot.fire_command("ap");
    cmd.pos_mm.x = 2500.0;
    s.fire(&cmd);
    s
}

#[test]
fn a_cook_off_replays_exactly() {
    for cell in cells() {
        let go = |seed: u64| {
            let mut s = rack_shot(cell, seed);
            while s.sim.time < 0.2 {
                s.sim.step();
            }
            s
        };
        let a = go(3);
        assert!(a.sim.cooked_off(0), "{cell} mm: it did not cook off");
        let cooked = a.sim.events.iter();
        let cooked = cooked.filter(|e| matches!(e.kind, EventKind::CookOff { tank: 0, .. }));
        assert_eq!(cooked.count(), 1, "{cell} mm: told once");
        assert_eq!(a.sim.state_hash(), go(3).sim.state_hash(), "{cell} mm");
        let mut again = a.log.rerun(&a.sim.data, a.sim.steps);
        while !again.advance(1000) {}
        assert_eq!(again.sim.state_hash(), a.sim.state_hash(), "{cell} mm");
        assert_ne!(a.sim.state_hash(), go(4).sim.state_hash(), "{cell} mm");
    }
}

/// A shell from behind through the engine compartment of the Panzer IV.
#[test]
fn a_shell_through_the_engine_compartment_damages_the_engine() {
    use overmatch_core::modules::ModuleCondition;
    for cell in cells() {
        let data = GameData::embedded();
        let section = &data.tank("hartmann").unwrap().front;
        let at = V2::new(2000.0, 8.0);
        let mut engines = section.modules.iter();
        let engine = engines.find(|m| m.kind == ModuleKind::Engine).unwrap();
        let (lo, hi) = engine.shape.bbox();
        let setup = RangeSetup {
            terrain: Vec::new(),
            resolution: Resolution { cell_mm: cell },
            plates: Vec::new(),
            dummies: Vec::new(),
            tanks: vec![TankSpec {
                tank: "hartmann".into(),
                facing: Facing::Front,
                at,
                crew: Vec::new(),
            }],
        };
        let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
        let shot = DirectShot {
            velocity: 760.0,
            direction_deg: 180.0,
            yaw_deg: 0.0,
            aim: (lo + hi) * 0.5 + at,
        };
        let mut cmd = shot.fire_command("ap");
        cmd.pos_mm.x = at.x + section.bounds().unwrap().1.x + 300.0;
        sim.fire(&cmd);
        while sim.report.decided_at_s.is_none() {
            sim.step();
        }
        run(&mut sim, 5e-3);
        let state = sim.tank_state(0);
        let engine = state.modules.iter().find(|m| m.kind == ModuleKind::Engine);
        let engine = engine.unwrap();
        println!(
            "{cell} mm: {:?}, engine {:.1}% lost",
            sim.report.outcome,
            engine.lost * 100.0
        );
        assert!(
            engine.condition >= ModuleCondition::Damaged,
            "{cell} mm: {engine:?}"
        );
    }
}

/// How long a shot may go on once it has set a tank's ammunition off: the violent part, the fire
/// after it and the pieces coming to rest, s of sim time. (Placeholder. Heat that can no longer
/// light anything does not count: it only cools, for a minute or more.)
const COOK_OFF_MOST_S: f64 = 15.0;

/// Steps `sim` until it is at rest, and says how long that took.
fn until_at_rest(sim: &mut Sim, most: f64) -> f64 {
    let start = sim.time;
    while sim.phase() != overmatch_core::SimPhase::Idle && sim.time - start < most + 1.0 {
        sim.step();
    }
    sim.time - start
}

/// The shot Solomon saw go on past a minute: HEAT into the Tiger's lower front, in its level.
/// The hole it burns stays hot for a minute, which kept the shot from ending.
#[test]
fn heat_into_the_tigers_nose_ends_in_seconds() {
    use overmatch_core::attack::{Aimed, Levels};
    let data = GameData::embedded();
    let levels = Levels::embedded(&data);
    let level = levels
        .levels
        .iter()
        .find(|l| l.id == "tiger_front")
        .unwrap();
    for res in overmatch_core::testing::presets() {
        let mut s = level.start(&data, res, 1).unwrap();
        let aimed = Aimed {
            shell: "heat_105".into(),
            at: V2::new(120.0, 800.0),
            gun_height_m: level.gun_height_m,
        };
        let cmd = level.fire_command(&data, &SimParams::test_range(), res, &aimed);
        s.fire(&cmd.expect("it misses"));
        let took = until_at_rest(&mut s.sim, COOK_OFF_MOST_S);
        println!("{} mm: at rest after {took:.2} s", res.cell_mm);
        assert!(s.sim.report.outcome.is_some());
        assert!(took < COOK_OFF_MOST_S, "{} mm: {took:.2} s", res.cell_mm);
    }
}

/// A round going off in any ammo rack of any tank, whatever the rack's layout: the shot is over,
/// fire and all, within the limit.
#[test]
fn every_cook_off_ends_in_seconds() {
    let data = GameData::embedded();
    let mut cases = Vec::new();
    for def in &data.tanks {
        for facing in [Facing::Front, Facing::Side] {
            let racks = def.section(facing).modules.iter();
            let racks = racks.filter(|m| m.kind == ModuleKind::AmmoRack).count();
            cases.extend((0..racks).map(|r| (def.id.clone(), facing, r)));
        }
    }
    assert!(cases.len() > 10, "{} racks", cases.len());
    let took = overmatch_core::testing::par_map(cases.clone(), |(tank, facing, r)| {
        let section = data.tank(&tank).unwrap().section(facing);
        let at = V2::new(2000.0, 8.0);
        let setup = RangeSetup {
            terrain: Vec::new(),
            resolution: Resolution::DEFAULT,
            plates: Vec::new(),
            dummies: section.dummies(facing, at),
            tanks: vec![TankSpec {
                tank,
                facing,
                at,
                crew: Vec::new(),
            }],
        };
        let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
        // (A round's filler, or if the rack holds none, what burns in it.)
        let rounds = overmatch_core::testing::rack_cell(&sim, 0, r, true);
        let k = rounds.or_else(|| overmatch_core::testing::rack_cell(&sim, 0, r, false));
        sim.ignite(k.expect("nothing in the rack burns"));
        let took = until_at_rest(&mut sim, COOK_OFF_MOST_S);
        assert!(sim.cooked_off(0) || rounds.is_some());
        took
    });
    for ((tank, facing, r), took) in cases.iter().zip(&took) {
        println!("{tank} {facing:?} rack {r}: at rest after {took:.2} s");
    }
    for ((tank, facing, r), took) in cases.iter().zip(&took) {
        assert!(
            *took < COOK_OFF_MOST_S,
            "{tank} {facing:?} rack {r}: {took:.2} s"
        );
    }
}
