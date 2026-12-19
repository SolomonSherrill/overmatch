//! A block of sand dropped onto the ground: how it moves and what heap it makes.
//! `cargo run --release -p overmatch_core --example heap`

use overmatch_core::{GameData, RangeSetup, Resolution, Sim, SimParams, Terrain, V2};

fn main() {
    let data = GameData::embedded();
    let sand = data.material_id("sand").unwrap();
    for (_, cell_mm) in Resolution::PRESETS {
        let setup = RangeSetup {
            terrain: vec![Terrain::Berm {
                material: "sand".into(),
                points: vec![
                    V2::new(950.0, 100.0),
                    V2::new(1050.0, 100.0),
                    V2::new(1050.0, 400.0),
                    V2::new(950.0, 400.0),
                ],
            }],
            plates: Vec::new(),
            ..RangeSetup::single_plate(Resolution { cell_mm }, "rha", 10.0, 0.0)
        };
        let params = SimParams {
            window_w_mm: 2000.0,
            window_h_mm: 1000.0,
            ..Default::default()
        };
        let mut sim = Sim::new(&data, params, &setup, 1);
        let mut last = 0;
        for n in 0..15 {
            sim.advance_to(0.1 * (n + 1) as f64, 10_000_000);
            println!(
                "{cell_mm} mm t {:.1} moved {} (+{}) phase {:?} flags {}",
                sim.time,
                sim.grains.moved,
                sim.grains.moved - last,
                sim.phase(),
                sim.grid.grains.count()
            );
            last = sim.grains.moved;
        }
        let g = &sim.grid;
        let tops: Vec<usize> = (0..g.w)
            .map(|i| {
                (1..g.h)
                    .rev()
                    .find(|&j| g.mat[g.idx(i, j)] == sand)
                    .unwrap_or(0)
            })
            .collect();
        let s: Vec<String> = tops
            .iter()
            .step_by((20.0 / cell_mm) as usize)
            .map(|t| format!("{}", (*t as f32 * cell_mm) as i32))
            .collect();
        println!("{}", s.join(" "));
    }
}
