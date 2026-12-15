//! Plate temperature vs sim time for one shot: heat <shell> <thickness> <cell>
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::{AIR, GameData, Resolution, Sim, SimParams};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let t: f64 = a[1].parse().unwrap();
    let cell: f32 = a[2].parse().unwrap();
    let data = GameData::embedded();
    let spec =
        ScenarioSpec::single_plate(Resolution { cell_mm: cell }, "rha", t, 0.0, &a[0], 760.0);
    let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, spec.seed);
    sim.fire(&spec.fire_command());
    let mut next = 0.0;
    let mut first = None;
    while sim.time < 0.6 {
        sim.step();
        if first.is_none() && sim.report.first_contact_s.is_some() {
            first = sim.report.first_contact_s;
        }
        if sim.time >= next {
            let g = &sim.grid;
            let (mut tmax, mut n500, mut n800) = (0.0f32, 0, 0);
            for k in 0..g.mat.len() {
                if g.mat[k] != AIR {
                    tmax = tmax.max(g.temp[k]);
                    if g.temp[k] > 500.0 {
                        n500 += 1
                    }
                    if g.temp[k] > 800.0 {
                        n800 += 1
                    }
                }
            }
            let hot_chunks = g.chunk_hot.iter().filter(|h| **h).count();
            let bodymax = sim
                .bodies
                .iter()
                .flat_map(|b| b.cells.iter().filter(|c| c.alive).map(|c| c.temp))
                .fold(0.0f32, f32::max);
            println!(
                "t={:8.3}ms since_contact={:8.3}ms plate_tmax={tmax:6.0}K cells>500K={n500} >800K={n800} hot_chunks={hot_chunks} body_tmax={bodymax:.0}K",
                sim.time * 1e3,
                first.map(|f| (sim.time - f) * 1e3).unwrap_or(-1.0)
            );
            next = if sim.time < 1e-3 {
                sim.time + 0.05e-3
            } else {
                sim.time * 1.6
            };
        }
    }
}
