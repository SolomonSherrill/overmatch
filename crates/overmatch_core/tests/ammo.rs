//! Ammunition: cases, wet and dry racks, the round in the breech.

use overmatch_core::data::GameData;
use overmatch_core::debris::DebrisKind;
use overmatch_core::geom::V2;
use overmatch_core::tank::{Facing, ModuleKind, Stowage, TankSpec};
use overmatch_core::{PlateSpec, RangeSetup, Resolution, Sim, SimParams};

/// The cell sizes (Standard alone in the quick tier).
fn cells() -> Vec<f32> {
    overmatch_core::testing::cells()
}

fn block(material: &str, from: f64, thickness_mm: f64) -> PlateSpec {
    PlateSpec {
        material: material.into(),
        thickness_mm,
        height_mm: 240.0,
        angle_deg: 0.0,
        center: V2::new(from + 0.5 * thickness_mm, 400.0),
    }
}

fn world(data: &GameData, cell_mm: f32, plates: Vec<PlateSpec>, tanks: Vec<TankSpec>) -> Sim {
    let setup = RangeSetup {
        terrain: Vec::new(),
        resolution: Resolution { cell_mm },
        plates,
        dummies: Vec::new(),
        tanks,
    };
    Sim::new(data, SimParams::test_range(), &setup, 1)
}

fn run(sim: &mut Sim, seconds: f64) {
    let end = sim.time + seconds;
    while sim.time < end {
        sim.step();
    }
}

/// Is any propellant alight, or gone?
fn lit(sim: &Sim) -> bool {
    let mut e = sim.events.iter();
    e.any(|e| matches!(e.kind, overmatch_core::EventKind::Ignited { .. }))
}

/// A hot steel fragment of 10 g with this much energy, at the powder: through a case wall of
/// brass (2 mm, as the rounds have) or straight at it.
fn at_powder(cased: bool, joules: f64, cell: f32) -> bool {
    let data = GameData::embedded();
    let mut plates = vec![block("propellant", 804.0, 80.0)];
    if cased {
        plates.insert(0, block("brass", 800.0, 2.0));
    }
    let mut sim = world(&data, cell, plates, Vec::new());
    let kg = 0.01;
    let v = V2::new((2.0 * joules / kg).sqrt(), 0.0);
    let steel = data.material_id("rha").unwrap();
    sim.spawn_debris(
        V2::new(700.0, 400.0),
        v,
        kg as f32,
        steel,
        900.0,
        DebrisKind::Spall,
    );
    run(&mut sim, 0.02);
    lit(&sim)
}

/// A glowing fragment that lights bare powder at a touch does nothing to powder in its case unless
/// it breaks the case; one that breaks it does.
#[test]
fn powder_in_its_case_lights_only_when_the_case_is_broken() {
    for cell in cells() {
        assert!(at_powder(false, 20.0, cell), "{cell} mm: bare powder");
        assert!(
            !at_powder(true, 20.0, cell),
            "{cell} mm: through an unbroken case"
        );
        assert!(
            at_powder(true, 5000.0, cell),
            "{cell} mm: through a broken case"
        );
    }
}

/// The M4 Sherman (wet stowage) with its racks as they are, or dry.
fn sherman(cell: f32, stowage: Stowage) -> (Sim, V2, V2) {
    let mut data = GameData::embedded();
    let tank = data.tanks.iter_mut().find(|t| t.id == "sherman").unwrap();
    for m in tank
        .front
        .modules
        .iter_mut()
        .filter(|m| m.kind == ModuleKind::AmmoRack)
    {
        m.rack.get_or_insert_with(Default::default).stowage = stowage;
    }
    let at = V2::new(3000.0, 100.0);
    let section = tank.front.clone();
    let spec = TankSpec {
        tank: "sherman".into(),
        facing: Facing::Front,
        at,
        crew: Vec::new(),
    };
    let sim = world(&data, cell, Vec::new(), vec![spec]);
    let rack = section
        .modules
        .iter()
        .find(|m| m.kind == ModuleKind::AmmoRack)
        .unwrap();
    let (lo, hi) = rack.shape.bbox();
    (sim, lo + at, hi + at)
}

/// Fragments for run `seed`: from the air beside the rack, at points in it.
fn spray(sim: &mut Sim, (lo, hi): (V2, V2), seed: u64) {
    let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut next = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 11) as f64 / (1u64 << 53) as f64
    };
    let steel = sim.data.material_id("rha").unwrap();
    for _ in 0..12 {
        let from = V2::new(lo.x - 120.0, lo.y + (hi.y - lo.y) * next());
        let to = lo + V2::new((hi.x - lo.x) * next(), (hi.y - lo.y) * next());
        let speed = 200.0 + 900.0 * next();
        let kg = (0.003 + 0.02 * next()) as f32;
        let v = (to - from).norm() * speed;
        let (i, j) = sim.grid.cell_at(from.x, from.y).unwrap();
        if sim.grid.mat[sim.grid.idx(i, j)] == overmatch_core::AIR {
            sim.spawn_debris(from, v, kg, steel, 900.0, DebrisKind::Spall);
        }
    }
}

/// The same seeded fragments cook off a dry rack more often than a wet one: the water slows them
/// and takes their heat.
#[test]
fn wet_racks_cook_off_less_often_than_dry_ones() {
    for cell in cells() {
        let mut cooked = [0, 0];
        for (n, stowage) in [Stowage::Dry, Stowage::Wet].into_iter().enumerate() {
            for seed in 0..24 {
                let (mut sim, lo, hi) = sherman(cell, stowage);
                spray(&mut sim, (lo, hi), seed);
                run(&mut sim, 0.05);
                cooked[n] += sim.cooked_off(0) as usize;
            }
        }
        println!("{cell} mm: dry {}, wet {} of 24", cooked[0], cooked[1]);
        assert!(cooked[0] > 0, "{cell} mm: the fragments do nothing");
        assert!(
            cooked[1] < cooked[0],
            "{cell} mm: dry {}, wet {}",
            cooked[0],
            cooked[1]
        );
    }
}
