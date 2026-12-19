//! The 120 mm rod through a thick plate, step by step at both sizes: its speed, nose and tail, so
//! the rate it penetrates (u) and wears (v - u) can be compared.
//! usage: rod_trace [mm] [v]
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::{GameData, Resolution, Sim, SimParams};

fn main() {
    let a: Vec<f64> = std::env::args()
        .skip(1)
        .map(|s| s.parse().unwrap())
        .collect();
    let mm = *a.first().unwrap_or(&480.0);
    let v = *a.get(1).unwrap_or(&1650.0);
    let data = GameData::embedded();
    for cell in [4.0f32, 2.0] {
        let spec = ScenarioSpec::single_plate(
            Resolution { cell_mm: cell },
            "rha",
            mm,
            0.0,
            "apfsds_120",
            v,
        );
        let mut params = SimParams::default();
        // (HEAT=0 to see what the plate's heating does.)
        if let Some(h) = std::env::var("HEAT").ok().and_then(|h| h.parse().ok()) {
            params.heat_fraction = h;
        }
        let mut sim = Sim::new(&data, params, &spec.setup, spec.seed);
        sim.fire(&spec.fire_command());
        let mut last = -1.0;
        let mut measured = false;
        println!("== {cell} mm cells");
        println!(
            "t us | v m/s | nose x | tail x | length mm | mass kg | in contact | primary | bodies"
        );
        while sim.time < 1.2e-3 {
            sim.step();
            // (The biggest piece of the rod still going.)
            let rod = sim
                .bodies
                .iter()
                .filter(|b| b.alive && !b.exited && b.shell_id == "apfsds_120")
                .max_by(|a, b| a.mass.total_cmp(&b.mass));
            let Some(b) = rod else {
                break;
            };
            let pieces = sim.bodies.iter().filter(|b| b.alive && !b.exited).count();
            let xs = b
                .cells
                .iter()
                .filter(|c| c.alive)
                .map(|c| b.cell_world(c).x);
            let (lo, hi) = xs.fold((f64::MAX, f64::MIN), |(l, h), x| (l.min(x), h.max(x)));
            if sim.report.first_contact_s.is_none() {
                continue;
            }
            let t = (sim.time - sim.report.first_contact_s.unwrap()) * 1e6;
            if t - last >= 100.0 {
                last = t;
                println!(
                    "{t:.0} | {:.0} | {hi:.0} | {lo:.0} | {:.0} | {:.3} | {} | {} | {pieces}",
                    b.vel.len(),
                    hi - lo,
                    b.mass,
                    b.in_contact,
                    b.primary
                );
            }
            if b.vel.len() < 50.0 {
                break;
            }
            // (Once, at 400 us: how wide the hole is behind the nose, mm of air across it, at
            // depths into the plate; the rod is 26 mm across.)
            if (400.0..400.0 + 1.0).contains(&t)
                || (t > 400.0 && !std::mem::replace(&mut measured, true))
            {
                let front = 860.0 - 0.5 * mm;
                let mut widths = Vec::new();
                for depth in [40.0, 100.0, 160.0, 220.0] {
                    let x = front + depth;
                    let mut air = 0;
                    let mut y = 450.0 - 80.0;
                    while y < 450.0 + 80.0 {
                        if let Some((i, j)) = sim.grid.cell_at(x, y)
                            && sim.grid.mat[sim.grid.idx(i, j)] == overmatch_core::data::AIR
                        {
                            air += 1;
                        }
                        y += cell as f64;
                    }
                    widths.push(format!("{depth}: {} mm", air as f64 * cell as f64));
                }
                println!("hole at {t:.0} us: {widths:?}");
            }
        }
    }
}
