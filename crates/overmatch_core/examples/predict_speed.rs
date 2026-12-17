//! How long a prediction takes: one run after the other on one thread, from a saved setup.
//! `cargo run --release --example predict_speed -- setup.ron [cell_mm]`

use overmatch_core::predict::Attempt;
use overmatch_core::setup::Fire;
use overmatch_core::{GameData, Gun, Odds, Resolution, SavedSetup, Sim, SimParams};
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("a setup file");
    let text = std::fs::read_to_string(&path).expect("cannot read the setup");
    let mut setup = SavedSetup::from_ron(&text).expect("cannot parse the setup");
    if let Some(cell_mm) = args.next().and_then(|a| a.parse().ok()) {
        setup.range.resolution = Resolution { cell_mm };
    }
    let data = GameData::embedded();
    let params = SimParams::test_range();
    let shell = data.shell(&setup.shell).expect("unknown shell");
    let gun = match &setup.fire {
        Fire::Gun(gun) => gun.clone(),
        // (At the same point, from as far away as in the game.)
        Fire::Direct(d) => {
            let mut gun = Gun {
                range_m: 500.0,
                height_m: 1.2,
                aim_mm: d.aim.y,
                aim_x_mm: d.aim.x,
                elevation_deg: 0.0,
            };
            gun.solve_aim(shell);
            gun
        }
    };
    let cell = setup.range.resolution.cell_mm as f64;
    let shot = gun.fire_command(shell, params.window_h_mm as f64, cell);
    let shot = shot.expect("the shot misses the window");
    let start = Instant::now();
    let world = Sim::new(&data, params, &setup.range, setup.seed);
    let built = start.elapsed();
    let start = Instant::now();
    let hash = world.state_hash();
    println!(
        "built in {built:.1?}, hashed in {:.1?} ({hash:016x})",
        start.elapsed()
    );
    let mut odds = Odds::default();
    for n in 0..data.prediction.runs {
        let start = Instant::now();
        let mut run = Attempt::new(&world, &shot, setup.seed, n);
        let copied = start.elapsed();
        let mut slowest = std::time::Duration::ZERO;
        let mut steps = 0;
        let outcome = loop {
            let step = Instant::now();
            let decided = run.advance(1);
            slowest = slowest.max(step.elapsed());
            steps += 1;
            if let Some(o) = decided {
                break o;
            }
        };
        odds.add(outcome);
        let all = start.elapsed();
        println!(
            "{n:2}: {outcome:?} in {all:.1?}: copy {copied:.1?}, {steps} steps, slowest {slowest:.1?}"
        );
    }
    println!("{odds:?}");
}
