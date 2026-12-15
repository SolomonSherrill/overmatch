use overmatch_core::scenario::{ScenarioSpec, run_with};
use overmatch_core::{GameData, Resolution, SimParams};
fn main() {
    let data = GameData::embedded();
    let cell: f32 = std::env::args()
        .nth(1)
        .map(|s| s.parse().unwrap())
        .unwrap_or(8.0);
    for angle in [20.0, 60.0, 80.0] {
        for k in 0..4u64 {
            let mut spec = ScenarioSpec::single_plate(
                Resolution { cell_mm: cell },
                "rha",
                40.0,
                angle,
                "ap",
                760.0,
            );
            spec.yaw_deg = k as f64 * 0.7 - 1.0;
            spec.aim.y += k as f64 * 3.0;
            spec.seed = k;
            let (r, sim) = run_with(&data, &SimParams::default(), &spec);
            let s = sim.bodies.iter().find(|b| b.primary).unwrap();
            println!(
                "{angle} k={k}: {:?} at {:?}us v=({:.0},{:.0}) com=({:.0},{:.0}) alive={} stopped={} interactions={:?}",
                r.outcome,
                r.decided_at_s.map(|t| (t * 1e6) as i64),
                s.vel.x,
                s.vel.y,
                s.com_world().x,
                s.com_world().y,
                s.alive,
                s.stopped,
                r.interactions
                    .iter()
                    .map(|i| (i.owner, i.kind))
                    .collect::<Vec<_>>()
            );
        }
    }
}
