//! How far shells get into the ground: prints depth in packed soil and sand at each cell size.
//! `cargo run --release -p overmatch_core --example soil`

use overmatch_core::scenario::finish;
use overmatch_core::{FireCommand, GameData, RangeSetup, Resolution, Sim, SimParams, Terrain, V2};

fn main() {
    let mut data = GameData::embedded();
    let args: Vec<String> = std::env::args().collect();
    let material = args.get(1).map_or("soil", |s| s.as_str());
    let speed: f64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(760.0);
    // (To try another strength.)
    if let Some(y) = args.get(3).and_then(|s| s.parse::<f32>().ok()) {
        let m = data.material_id(material).unwrap();
        data.materials[m as usize - 1].yield_mpa = y;
    }
    let quiet = args.get(4).is_some();
    for (_, cell_mm) in Resolution::PRESETS {
        let t0 = std::time::Instant::now();
        let setup = RangeSetup {
            terrain: vec![Terrain::Berm {
                material: material.into(),
                points: vec![
                    V2::new(600.0, 0.0),
                    V2::new(3800.0, 0.0),
                    V2::new(3800.0, 1000.0),
                    V2::new(600.0, 1000.0),
                ],
            }],
            ..RangeSetup::single_plate(Resolution { cell_mm }, "rha", 10.0, 0.0)
        };
        let setup = RangeSetup {
            plates: Vec::new(),
            ..setup
        };
        let params = SimParams {
            window_w_mm: 4000.0,
            window_h_mm: 1400.0,
            ..Default::default()
        };
        let mut sim = Sim::new(&data, params, &setup, 1);
        sim.fire(&FireCommand {
            shell: "ap".into(),
            pos_mm: V2::new(300.0, 500.0),
            vel: V2::new(speed, 0.0),
            yaw_deg: 0.0,
        });
        let soil = data.material_id(material).unwrap();
        let stats = |sim: &Sim| {
            let g = &sim.grid;
            let (mut n, mut loose, mut sum) = (0, 0, 0.0);
            for k in g.solid_cells() {
                if g.mat[k] == soil {
                    n += 1;
                    sum += g.integ[k];
                    loose += (g.integ[k] < 0.75) as usize;
                }
            }
            format!(
                "cells {n} loose {loose} mean integ {:.3} destroyed {} moved {}",
                sum / n as f32,
                sim.report.cells_destroyed,
                sim.grains.moved
            )
        };
        if !quiet {
            println!("start {}", stats(&sim));
        }
        for _ in 0..if quiet { 0 } else { 6 } {
            sim.advance_to(sim.time + 1e-3, 1_000_000);
            let b = sim.bodies.iter().find(|b| b.primary).unwrap();
            println!(
                "t {:.4} nose {:.0} v {:.0} {}",
                sim.time,
                b.nose_world().x,
                b.speed(),
                stats(&sim)
            );
        }
        finish(&mut sim, 0.0);
        let b = sim.bodies.iter().find(|b| b.primary).unwrap();
        println!(
            "{cell_mm} mm: {:?} nose at x {:.0} (depth {:.0} mm) speed {:.0} path {:.0} debris {} moved {} steps {} t {:.3}s wall {:.1}s",
            sim.report.outcome,
            b.nose_world().x,
            b.nose_world().x - 600.0,
            b.speed(),
            sim.report.path_mm,
            sim.report.debris_spawned,
            sim.grains.moved,
            sim.steps,
            sim.time,
            t0.elapsed().as_secs_f64()
        );
    }
}
