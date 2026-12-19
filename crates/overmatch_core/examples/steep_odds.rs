//! The prediction's odds for shells at 760 m/s on a plate, as tests/prediction.rs asks them.
//! usage: steep_odds <mm> <deg> <cell mm> <shell>...
use overmatch_core::predict::predict;
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::{GameData, Resolution, Sim, SimParams};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (mm, deg, cell): (f64, f64, f32) = (
        a[0].parse().unwrap(),
        a[1].parse().unwrap(),
        a[2].parse().unwrap(),
    );
    let data = GameData::embedded();
    for shell in &a[3..] {
        let res = Resolution { cell_mm: cell };
        let spec = ScenarioSpec::single_plate(res, "rha", mm, deg, shell, 760.0);
        let world = Sim::new(&data, SimParams::default(), &spec.setup, 1);
        let odds = predict(&world, &spec.fire_command(), 7, data.prediction.runs);
        println!("{shell}: {odds:?}");
    }
}
