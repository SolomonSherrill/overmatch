//! HE shells head-on into plates of RHA at both sizes: how tall a hole the burst opens through the
//! plate (rows open all the way through), and what of the plate it throws out behind it.
//! usage: he_breach <shell>...   (env PLATES: comma-separated mm)
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::{GameData, Resolution, Sim, SimParams};

fn main() {
    let data = GameData::embedded();
    let shells: Vec<String> = std::env::args().skip(1).collect();
    let plates: Vec<f64> = std::env::var("PLATES").map_or(
        vec![4.0, 6.0, 8.0, 10.0, 13.0, 16.0, 20.0, 25.0, 40.0],
        |s| s.split(',').map(|x| x.parse().unwrap()).collect(),
    );
    let rha = data.material_id("rha").unwrap();
    for shell in &shells {
        let v = data.shell(shell).unwrap().muzzle_velocity;
        for cell in [4.0f32, 2.0] {
            for &mm in &plates {
                let spec = ScenarioSpec::single_plate(
                    Resolution { cell_mm: cell },
                    "rha",
                    mm,
                    0.0,
                    shell,
                    v,
                );
                let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, spec.seed);
                sim.fire(&spec.fire_command());
                while sim.time < 2e-3 {
                    sim.step();
                }
                let c = spec.setup.plates[0].center;
                let g = &sim.grid;
                let cm = cell as f64;
                let n = (mm / cm).ceil() as i64;
                let rows = (0.5 * spec.setup.plates[0].height_mm / cm) as i64 - 1;
                let open = (-rows..=rows)
                    .filter(|&r| {
                        let y = c.y + r as f64 * cm;
                        (0..n).all(|k| {
                            let x = c.x - 0.5 * mm + (k as f64 + 0.5) * cm;
                            g.cell_at(x, y).is_none_or(|(i, j)| g.mat[g.idx(i, j)] == 0)
                        })
                    })
                    .count();
                let back = c.x + 0.5 * mm;
                let debris = sim
                    .debris
                    .iter()
                    .filter(|d| d.alive && d.mat == rha && d.x as f64 > back);
                let (kg_d, fast_d) = debris.fold((0.0, 0.0f64), |(m, f), d| {
                    (m + d.mass as f64, f.max(d.speed() as f64))
                });
                let bodies = sim
                    .bodies
                    .iter()
                    .filter(|b| b.alive && !b.primary && b.com_world().x > back);
                let (kg_b, fast_b) =
                    bodies.fold((0.0, 0.0f64), |(m, f), b| (m + b.mass, f.max(b.vel.len())));
                println!(
                    "{shell} {cell} mm cells, {mm:4} mm: hole {:4.0} mm tall; plate behind {:.2} kg (fastest {:.0} m/s)",
                    open as f64 * cm,
                    kg_d + kg_b,
                    fast_d.max(fast_b)
                );
            }
        }
    }
}
