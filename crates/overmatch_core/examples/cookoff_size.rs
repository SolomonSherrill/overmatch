//! The cook-off of tests/speed.rs `a_cook_off`: what happens in its half second.
//! usage: cookoff_size
use overmatch_core::events::EventKind;
use overmatch_core::gun::Gun;
use overmatch_core::tank::{Facing, ModuleKind, TankSpec};
use overmatch_core::{GameData, RangeSetup, Resolution, Sim, SimParams, V2};

fn main() {
    let data = GameData::embedded();
    let cell_mm = 4.0f32;
    let def = data.tank("hartmann").unwrap();
    let section = def.section(Facing::Front);
    let at = V2::new(3000.0, 8.0);
    let rack = section
        .modules
        .iter()
        .find(|m| m.kind == ModuleKind::AmmoRack);
    let (lo, hi) = rack.unwrap().shape.bbox();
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
    let apcr = data.shell("apcr").unwrap();
    let params = SimParams::test_range();
    let mut gun = Gun {
        range_m: 100.0,
        height_m: 2.0,
        aim_mm: at.y + lo.y + 0.4 * (hi.y - lo.y),
        aim_x_mm: at.x + 0.5 * (lo.x + hi.x),
        elevation_deg: 0.0,
    };
    gun.solve_aim(apcr);
    let shot = gun
        .fire_command(apcr, params.window_h_mm as f64, cell_mm as f64)
        .unwrap();
    let mut sim = Sim::new(&data, params.clone(), &setup, 1);
    sim.fire(&shot);
    let cooked = |s: &Sim| {
        s.events
            .iter()
            .any(|e| matches!(e.kind, EventKind::CookOff { .. }))
    };
    while !cooked(&sim) && sim.time < 10.0 {
        sim.step();
    }
    let t0 = sim.time;
    println!("outcome {:?}, cook-off at {:.4} s", sim.report.outcome, t0);
    while sim.time < t0 + 0.5 {
        sim.step();
    }
    let mut kinds: std::collections::BTreeMap<String, usize> = Default::default();
    for e in &sim.events {
        let k = format!("{:?}", e.kind);
        let k = k.split([' ', '{', '(']).next().unwrap().to_string();
        *kinds.entry(k).or_default() += 1;
    }
    println!("events {kinds:?}");
    println!("debris {}, bodies {}", sim.debris.len(), sim.bodies.len());
}
