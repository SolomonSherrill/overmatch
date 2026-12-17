//! What gets through a tank's front: every shell at its muzzle speed, level, up the whole height.
//! usage: front [tank] [cell mm] [shell,shell...]
use overmatch_core::scenario::finish;
use overmatch_core::{
    CrewState, Facing, FireCommand, GameData, Outcome, RangeSetup, Resolution, Sim, SimParams,
    TankSpec, V2,
};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let tank = a.first().map_or("warden", |s| s.as_str());
    let cell_mm: f32 = a.get(1).map_or(4.0, |s| s.parse().unwrap());
    let data = GameData::embedded();
    let all = data.shells.iter().map(|s| s.id.clone()).collect();
    let shells: Vec<String> = a
        .get(2)
        .map_or(all, |s| s.split(',').map(String::from).collect());
    let at = V2::new(1500.0, 0.0);
    let dummies = data
        .tank(tank)
        .unwrap()
        .section(Facing::Front)
        .dummies(Facing::Front, at);
    let setup = RangeSetup {
        resolution: Resolution { cell_mm },
        plates: Vec::new(),
        terrain: Vec::new(),
        tanks: vec![TankSpec {
            tank: tank.into(),
            facing: Facing::Front,
            at,
            crew: (0..dummies.len()).collect(),
        }],
        dummies,
    };
    let heights: Vec<f64> = (0..24).map(|n| 480.0 + 85.0 * n as f64).collect();
    println!("{tank}, front, {cell_mm} mm cells: height, outcome, crew down");
    for shell in &shells {
        let v = data.shell(shell).unwrap().muzzle_velocity;
        let one = |y: f64| {
            let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
            sim.fire(&FireCommand {
                shell: shell.clone(),
                pos_mm: V2::new(1000.0, y),
                vel: V2::new(v, 0.0),
                yaw_deg: 0.0,
            });
            finish(&mut sim, 3e-3);
            let down = |d: &&overmatch_core::dummy::Dummy| d.state == CrewState::Incapacitated;
            let down = sim.crew.dummies.iter().filter(down).count();
            (sim.report.outcome, down)
        };
        // (A few at a time.)
        let mut got = Vec::new();
        for some in heights.chunks(6) {
            std::thread::scope(|s| {
                let runs: Vec<_> = some.iter().map(|&y| s.spawn(move || one(y))).collect();
                got.extend(runs.into_iter().map(|r| r.join().unwrap()));
            });
        }
        let through = |g: &&(Option<Outcome>, usize)| g.0 == Some(Outcome::Penetrated);
        println!(
            "{shell:11} {:2} of {} through  {}",
            got.iter().filter(through).count(),
            got.len(),
            heights
                .iter()
                .zip(&got)
                .filter(|(_, g)| through(g) || g.1 > 0)
                .map(|(y, g)| format!("{y:.0}:{}/{}", g.0.map_or("?", |o| o.label()), g.1))
                .collect::<Vec<_>>()
                .join(" ")
        );
    }
}
