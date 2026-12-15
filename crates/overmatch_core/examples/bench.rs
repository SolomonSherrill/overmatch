//! Benchmark one impact at each resolution preset.
//! cargo run --release -p overmatch_core --example bench
use overmatch_core::scenario::{ScenarioSpec, run_with};
use overmatch_core::{GameData, Resolution, SimParams};
use std::time::Instant;

fn main() {
    let data = GameData::embedded();
    let params = SimParams::default();
    println!(
        "preset    cell  grid       impact_substeps  total_steps  sim_ms   wall_ms  Mcell-upd/s  wall_per_sim_ms  frame_ms@1x  frame_ms@0.25x"
    );
    for (name, cell) in Resolution::PRESETS {
        let mut spec = ScenarioSpec::single_plate(
            Resolution { cell_mm: cell },
            "rha",
            80.0,
            30.0,
            "ap",
            760.0,
        );
        spec.settle_s = 0.0005;
        // warm-up
        let _ = run_with(&data, &params, &spec);
        let t = Instant::now();
        let (r, sim) = run_with(&data, &params, &spec);
        let wall = t.elapsed().as_secs_f64();
        let sim_ms = (sim.time - r.first_contact_s.unwrap_or(0.0)) * 1e3;
        let per_sim_ms = wall * 1e3 / sim_ms.max(1e-9);
        // Display: 1x shows 1 ms of impact time per second, so a 120 fps frame covers 8.3 us.
        let frame_1x = per_sim_ms * (1.0 / 120.0);
        println!(
            "{name:9} {cell:4.1}  {:4}x{:<4}  {:15}  {:11}  {:6.3}  {:8.1}  {:11.1}  {:15.1}  {:11.2}  {:14.2}   ({:?})",
            sim.grid.w,
            sim.grid.h,
            r.impact_substeps,
            sim.steps,
            sim_ms,
            wall * 1e3,
            sim.cell_updates as f64 / wall / 1e6,
            per_sim_ms,
            frame_1x,
            frame_1x * 0.25,
            r.outcome
        );
    }
}
