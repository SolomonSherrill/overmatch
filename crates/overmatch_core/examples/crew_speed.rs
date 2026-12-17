//! How long it takes to simulate a crew that is hit and falls: a shot through a plate with four
//! dummies behind it. Prints ms of computing per ms of sim time while they fall, at each preset.

use overmatch_core::{
    Cut, DummySpec, FireCommand, GameData, RangeSetup, Resolution, Sim, SimParams, SimPhase, V2,
};

fn main() {
    let data = GameData::embedded();
    let only = std::env::args().nth(1);
    for (name, cell_mm) in Resolution::PRESETS {
        if only.as_ref().is_some_and(|o| o != name) {
            continue;
        }
        for cut in [Cut::SideOn, Cut::FrontOn] {
            let mut setup = RangeSetup::single_plate(Resolution { cell_mm }, "rha", 60.0, 0.0);
            setup.plates[0].center = V2::new(700.0, 1250.0);
            let d = |pose: &str, x: f64, y: f64| DummySpec {
                role: "none".into(),
                pose: pose.into(),
                cut,
                at: V2::new(x, y),
            };
            setup.dummies = vec![
                d("standing", 1500.0, 0.0),
                d("seated", 2500.0, 0.0),
                d("standing", 3500.0, 0.0),
                d("seated", 2300.0, 1500.0),
            ];
            let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 3);
            sim.fire(&FireCommand {
                shell: "ap".into(),
                pos_mm: V2::new(300.0, 1250.0),
                vel: V2::new(800.0, 0.0),
                yaw_deg: 0.0,
            });
            let mut at = Vec::new();
            let mut t = std::time::Instant::now();
            for until in [0.001, 0.003, 0.01, 0.1, 0.5, 1.0, 2.0] {
                let from = sim.time;
                while sim.time < until && sim.phase() != SimPhase::Idle {
                    sim.step();
                }
                let ms = t.elapsed().as_secs_f64() * 1e3;
                at.push(format!(
                    "{:.0}: {ms:.0} ({:.2})",
                    until * 1e3,
                    ms / ((sim.time - from) * 1e3).max(1e-9)
                ));
                t = std::time::Instant::now();
            }
            let n: Vec<usize> = sim.crew.dummies.iter().map(|d| d.parts.len()).collect();
            println!("{name} {cut:?}: {} pieces {n:?}", at.join("  "));
        }
    }
}
