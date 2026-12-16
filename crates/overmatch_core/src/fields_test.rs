use crate::data::GameData;
use crate::params::{Resolution, SimParams};
use crate::range::RangeSetup;
use crate::sim::Sim;

#[test]
fn stress_pulse_is_stable() {
    let data = GameData::embedded();
    for cell in [2.0f32, 4.0, 8.0] {
        let setup = RangeSetup::single_plate(Resolution { cell_mm: cell }, "rha", 80.0, 30.0);
        let mut sim = Sim::new(&data, SimParams::default(), &setup, 1);
        let (i, j) = sim.grid.cell_at(800.0, 450.0).unwrap();
        let k = sim.grid.idx(i, j);
        sim.grid.p[k] = 1000.0;
        sim.grid.activate(i, j);
        let dt = sim.dt_fine;
        let mut maxes = vec![];
        for s in 0..3000 {
            sim.step_fields(dt);
            if s % 300 == 0 {
                let m = sim
                    .grid
                    .solid_cells()
                    .fold(0.0f32, |a, k| a.max(sim.grid.p[k].abs()));
                maxes.push(m);
            }
        }
        let m = sim
            .grid
            .solid_cells()
            .fold(0.0f32, |a, k| a.max(sim.grid.p[k].abs()));
        println!(
            "cell {cell}: {maxes:?} final {m} cells destroyed {}",
            sim.report.cells_destroyed
        );
        assert!(m <= 1000.0, "unstable: {m}");
    }
}
