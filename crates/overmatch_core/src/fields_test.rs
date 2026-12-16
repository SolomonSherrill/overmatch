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
                let m = all_cells(&sim).fold(0.0f32, |a, k| a.max(sim.grid.p[k].abs()));
                maxes.push(m);
            }
        }
        let m = all_cells(&sim).fold(0.0f32, |a, k| a.max(sim.grid.p[k].abs()));
        println!(
            "cell {cell}: {maxes:?} final {m} cells destroyed {}",
            sim.report.cells_destroyed
        );
        assert!(m <= 1000.0, "unstable: {m}");
    }
}

/// Air too: nothing may be left behind there.
fn all_cells(sim: &Sim) -> impl Iterator<Item = usize> {
    let g = &sim.grid;
    (0..g.h).flat_map(move |j| (0..g.w).map(move |i| g.idx(i, j)))
}

/// Looking for loose pieces only round what has changed, or from the start of each short row of
/// cells, finds the same as looking at every cell,
/// and packing at any time changes nothing, in a range that is shot at, edited and shot at again.
#[test]
fn looking_locally_and_packing_change_nothing() {
    use crate::{AIR, FireCommand, V2};
    let data = GameData::embedded();
    let setup = RangeSetup::single_plate(Resolution { cell_mm: 4.0 }, "hhs", 30.0, 40.0);
    let fire = FireCommand {
        shell: "ap".into(),
        pos_mm: V2::new(300.0, 450.0),
        vel: V2::new(800.0, 0.0),
        yaw_deg: 0.0,
    };
    let mut sims = [0, 1].map(|_| Sim::new(&data, SimParams::test_range(), &setup, 5));
    let mut found = 0;
    for round in 0..3 {
        for sim in &mut sims {
            let mut plate = setup.plates[0].clone();
            plate.material = ["cast_steel", "ceramic", "rha"][round].into();
            plate.center.x += 150.0 * (round as f64 + 1.0);
            sim.set_plate(round + 1, Some(plate));
            sim.fire(&fire);
        }
        for n in 0..4000 {
            let [a, b] = &mut sims;
            a.step();
            b.step();
            if n % 7 == 0 {
                b.pack();
            }
            if n % 50 == 0 && a.removed_since_islands > 0 {
                let mut near = a.clone();
                let mut far = a.clone();
                far.grid.disturbed = a.grid.solid_cells().collect();
                far.grid.reshaped = false;
                let mut rows = a.clone();
                rows.grid.reshaped = true;
                let min = 38;
                let loose = near.loose_islands(min);
                assert_eq!(loose, far.loose_islands(min), "round {round}, step {n}");
                assert_eq!(loose, rows.loose_islands(min), "round {round}, step {n}");
                found += loose.len();
                assert!(loose.iter().flatten().all(|&k| a.grid.mat[k] != AIR));
            }
        }
        assert_eq!(sims[0].result_hash(), sims[1].result_hash(), "{round}");
    }
    assert!(found > 0, "nothing came loose");
}
