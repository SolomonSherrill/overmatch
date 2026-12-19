//! A cook-off in every ammo rack of every tank, each set alight at the cell of what burns nearest
//! the middle of the rack, and how long the shot then goes on: until the sim is at rest, the last
//! explosion, the last fire. (Works on any rack layout: blocks or single rounds.)
//! usage: rack_fires [tank]...   (CELL=2 for Fine)
use overmatch_core::recording::{Batch, Run};
use overmatch_core::session::Session;
use overmatch_core::tank::{Facing, ModuleKind, TankSpec};
use overmatch_core::{EventKind, GameData, RangeSetup, Resolution, SimParams, V2};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data = GameData::embedded();
    let cell_mm: f32 = std::env::var("CELL")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(4.0);
    for def in &data.tanks {
        if !args.is_empty() && !args.contains(&def.id) {
            continue;
        }
        for facing in [Facing::Front, Facing::Side] {
            let section = def.section(facing);
            let racks = section
                .modules
                .iter()
                .filter(|m| m.kind == ModuleKind::AmmoRack)
                .count();
            for r in 0..racks {
                let at = V2::new(2000.0, 8.0);
                let setup = RangeSetup {
                    terrain: Vec::new(),
                    resolution: Resolution { cell_mm },
                    plates: Vec::new(),
                    dummies: section.dummies(facing, at),
                    tanks: vec![TankSpec {
                        tank: def.id.clone(),
                        facing,
                        at,
                        crew: Vec::new(),
                    }],
                };
                let mut s = Session::new(&data, SimParams::test_range(), &setup, 1);
                let Some(k) = overmatch_core::testing::rack_cell(
                    &s.sim,
                    0,
                    r,
                    std::env::var("FILLER").is_ok(),
                ) else {
                    println!("{} {facing:?} rack {r}: nothing in it burns", def.id);
                    continue;
                };
                s.sim.ignite(k);
                let t0 = s.sim.time;
                let mut run = Run::new(s, 0);
                let mut next = 0.5;
                while !run.done() {
                    run.advance(100, &mut Batch::default());
                    let sim = &run.session.sim;
                    if std::env::var("VERBOSE").is_ok() && sim.time - t0 >= next {
                        next += 0.5;
                        let moving = sim
                            .bodies
                            .iter()
                            .filter(|b| b.alive && !b.exited && !b.asleep);
                        let fast = moving.clone().map(|b| b.speed()).fold(0.0, f64::max);
                        println!(
                            "   {:5.2} s: {:?}; {} pieces awake (fastest {fast:.1} m/s), {} particles moving, {} burning spots",
                            sim.time - t0,
                            sim.busy_with(),
                            moving.count(),
                            sim.debris.iter().filter(|d| d.alive && !d.resting).count(),
                            sim.fire.burning() as u8,
                        );
                    }
                }
                let sim = &run.session.sim;
                let last = |f: fn(&EventKind) -> bool| {
                    sim.events
                        .iter()
                        .filter(|e| f(&e.kind))
                        .map(|e| e.time - t0)
                        .fold(0.0, f64::max)
                };
                let boom = last(|k| matches!(k, EventKind::Explosion { .. }));
                let lit = last(|k| matches!(k, EventKind::Ignited { .. }));
                let booms = sim
                    .events
                    .iter()
                    .filter(|e| matches!(e.kind, EventKind::Explosion { .. }))
                    .count();
                println!(
                    "{:10} {facing:?} rack {r}: at rest after {:6.2} s; last lit {lit:5.2} s, {booms} explosions, last {boom:5.2} s; {:?}",
                    def.id,
                    sim.time - t0,
                    sim.busy_with(),
                );
            }
        }
    }
}
