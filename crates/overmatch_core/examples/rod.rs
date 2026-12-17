//! One long rod digging into a thick plate, step by step: usage: rod [shell] [mm] [m/s]
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::{GameData, Resolution, Sim, SimParams};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let shell = a.first().map_or("apfsds_120", |s| s.as_str());
    let mm: f64 = a.get(1).map_or(350.0, |s| s.parse().unwrap());
    let v: f64 = a.get(2).map_or(1650.0, |s| s.parse().unwrap());
    let data = GameData::embedded();
    for (_, cell_mm) in Resolution::PRESETS {
        for seed in 1..3 {
            let mut spec =
                ScenarioSpec::single_plate(Resolution { cell_mm }, "rha", mm, 0.0, shell, v);
            spec.setup.plates[0].center.x += 0.5 * (mm - 400.0).max(0.0);
            let front = spec.setup.plates[0].center.x - 0.5 * mm;
            (spec.seed, spec.yaw_deg) = (seed, 0.4 * (seed as f64 - 1.0));
            let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, spec.seed);
            sim.fire(&spec.fire_command());
            println!("{cell_mm} mm cells, shot {seed}");
            let mut next = 0.0;
            while sim.report.outcome.is_none() && sim.time < 3e-3 {
                sim.step();
                let Some(b) = sim.bodies.iter().find(|b| b.primary && b.alive) else {
                    break;
                };
                let nose = b.nose_world().x - front;
                if nose > next {
                    next += 25.0;
                    let n = b.cells.iter().filter(|c| c.alive).count();
                    println!(
                        "  {:6.1} us nose {nose:5.0} mm  speed {:5.0}  {:.2} kg  {n} cells  turned {:.1} deg, {:.0} rad/s  bodies {}",
                        sim.time * 1e6,
                        b.vel.len(),
                        b.mass,
                        b.angle.to_degrees(),
                        b.omega,
                        sim.bodies.iter().filter(|b| b.alive).count(),
                    );
                }
            }
            println!("  {:?} at {:.0} us", sim.report.outcome, sim.time * 1e6);
        }
    }
}
