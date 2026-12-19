//! Shells striking flat ground: how often they glance off, by angle.
//! `cargo run --release -p overmatch_core --example glance`

use overmatch_core::scenario::finish;
use overmatch_core::{FireCommand, GameData, RangeSetup, Resolution, Sim, SimParams, Terrain, V2};

fn main() {
    let data = GameData::embedded();
    let args: Vec<String> = std::env::args().collect();
    let material = args.get(1).map_or("soil", |s| s.as_str());
    for (_, cell_mm) in Resolution::PRESETS {
        for deg in [3.0, 6.0, 10.0, 15.0, 25.0] {
            let mut line = String::new();
            for n in 0..6 {
                let setup = RangeSetup {
                    terrain: vec![Terrain::Berm {
                        material: material.into(),
                        points: vec![
                            V2::new(0.0, 0.0),
                            V2::new(4000.0, 0.0),
                            V2::new(4000.0, 400.0),
                            V2::new(0.0, 400.0),
                        ],
                    }],
                    plates: Vec::new(),
                    ..RangeSetup::single_plate(Resolution { cell_mm }, "rha", 10.0, 0.0)
                };
                let params = SimParams {
                    window_w_mm: 4000.0,
                    window_h_mm: 1500.0,
                    ..Default::default()
                };
                let mut sim = Sim::new(&data, params, &setup, 1 + n);
                let d = V2::from_angle(-f64::to_radians(deg));
                let hit = V2::new(1200.0 + 37.0 * n as f64, 400.0);
                sim.fire(&FireCommand {
                    shell: "ap".into(),
                    pos_mm: hit - d * 300.0,
                    vel: d * 760.0,
                    yaw_deg: 0.6 * (n as f64 - 2.5),
                });
                finish(&mut sim, 0.0);
                line += &format!(" {}", sim.report.outcome.map_or("?", |o| o.label()));
            }
            println!("{cell_mm} mm {deg} deg:{line}");
        }
    }
}
