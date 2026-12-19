//! Predictions: what comes of many runs of one shot, and that they leave the world alone.

use overmatch_core::predict::predict;
use overmatch_core::scenario::{ScenarioSpec, finish};
use overmatch_core::{GameData, Odds, Resolution, Sim, SimParams};

/// The cell sizes (Standard alone in the quick tier).
fn cells() -> Vec<f32> {
    overmatch_core::testing::cells()
}
const SEED: u64 = 7;

fn odds(data: &GameData, cell_mm: f32, thick: f64, angle: f64) -> Odds {
    let res = Resolution { cell_mm };
    let spec = ScenarioSpec::single_plate(res, "rha", thick, angle, "ap", 760.0);
    let world = Sim::new(data, SimParams::default(), &spec.setup, 1);
    let odds = predict(&world, &spec.fire_command(), SEED, data.prediction.runs);
    assert_eq!(odds.runs(), data.prediction.runs);
    let shares = [odds.penetrated, odds.ricochet, odds.stopped, odds.missed].map(|n| odds.share(n));
    assert!((shares.iter().sum::<f64>() - 1.0).abs() < 1e-12, "{odds:?}");
    odds
}

/// Shots nobody has doubts about.
#[test]
fn clear_cases_are_clear() {
    let data = GameData::embedded();
    for cell in cells() {
        let thin = odds(&data, cell, 20.0, 0.0);
        assert!(thin.share(thin.penetrated) >= 0.9, "{cell} mm: {thin:?}");
        let thick = odds(&data, cell, 200.0, 0.0);
        assert!(thick.share(thick.stopped) >= 0.9, "{cell} mm: {thick:?}");
        // (Not 20 mm: a 76 mm shot nearly four times as wide as the plate is on the edge of
        // overmatching it, and whether it glances then turns on the shape of its nose. The
        // drawn M79 and the hand-drawn one before it both glance off 30 mm.)
        let steep = odds(&data, cell, 30.0, 75.0);
        assert!(steep.share(steep.ricochet) >= 0.5, "{cell} mm: {steep:?}");
    }
}

/// The same question gets the same answer, and asking does not change what happens.
#[test]
fn asking_is_free_of_consequences() {
    let data = GameData::embedded();
    let res = Resolution { cell_mm: 4.0 };
    // (Close to the limit, so that the runs differ.)
    let spec = ScenarioSpec::single_plate(res, "rha", 138.0, 10.0, "ap", 760.0);
    let shot = spec.fire_command();
    let fired = |ask: bool| {
        let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, 1);
        let mut said = Vec::new();
        for _ in 0..2 {
            if ask {
                said.push(predict(&sim, &shot, SEED, 8));
                said.push(predict(&sim, &shot, SEED, 8));
            }
            sim.fire(&shot);
            finish(&mut sim, 1e-4);
        }
        (sim.state_hash(), said)
    };
    let (with, said) = fired(true);
    assert_eq!(with, fired(false).0);
    for pair in said.chunks(2) {
        assert_eq!(pair[0], pair[1]);
    }
    // (The second shot is at what the first left: it can meet the first shell still behind the
    // plate, and then every run goes the same way. The first is the one close to the limit.)
    assert_ne!(said[0], said[2]);
    let o = said[0];
    let most = [o.penetrated, o.ricochet, o.stopped].into_iter().max();
    assert!(most < Some(o.runs()), "all the same: {o:?}");
}
