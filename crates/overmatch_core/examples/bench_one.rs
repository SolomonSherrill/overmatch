use overmatch_core::scenario::{ScenarioSpec, run_with};
use overmatch_core::{GameData, Resolution, SimParams};
fn main() {
    let cell: f32 = std::env::args()
        .nth(1)
        .map(|s| s.parse().unwrap())
        .unwrap_or(2.0);
    let data = GameData::embedded();
    let mut spec =
        ScenarioSpec::single_plate(Resolution { cell_mm: cell }, "rha", 80.0, 30.0, "ap", 760.0);
    spec.settle_s = 0.0005;
    for _ in 0..3 {
        let _ = run_with(&data, &SimParams::default(), &spec);
    }
}
