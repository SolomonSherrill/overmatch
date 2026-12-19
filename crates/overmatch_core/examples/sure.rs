//! How surely single shots win a level: for each aim point, how many of the prediction's runs
//! (every shot varied as the prediction varies it) end in a win, as par's check counts them.
//! usage: sure <level id> <range m> <shell id> <x>:<y from>:<y to>:<step mm>...
//! Aim points are in the tank's own drawing, mm.

use overmatch_core::attack::{Aimed, Levels};
use overmatch_core::predict::{Goal, solution_run};
use overmatch_core::{GameData, Resolution, SimParams, V2};
use std::sync::atomic::{AtomicUsize, Ordering};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 4 {
        eprintln!("usage: sure <level id> <range m> <shell id> <x>:<y from>:<y to>:<step mm>...");
        return;
    }
    let data = GameData::embedded();
    let levels = Levels::embedded(&data);
    let mut level = (levels.levels.iter())
        .find(|l| l.id == args[0])
        .expect("no such level")
        .clone();
    level.range_m = args[1].parse().expect("a range");
    let shell = &args[2];
    let rules = &levels.rules;
    let base = level.start(&data, Resolution::DEFAULT, rules.seed).unwrap();
    let goal = Goal {
        objective: level.objective,
        rules: rules.clone(),
    };
    let params = SimParams::test_range();
    let threads =
        std::thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(3).max(1));
    let mut best = 0;
    for spec in &args[3..] {
        let n: Vec<f64> = spec
            .split(':')
            .map(|v| v.parse().expect("a number"))
            .collect();
        let (x, mut y) = (n[0], n[1]);
        while y <= n[2] + 1e-9 {
            let aim = Aimed {
                shell: shell.clone(),
                at: V2::new(x, y),
                gun_height_m: level.gun_height_m,
            };
            let cmd = level.fire_command(&data, &params, Resolution::DEFAULT, &aim);
            let Some(cmd) = cmd else {
                println!("({x:.0}, {y:.0}): misses the window");
                y += n[3];
                continue;
            };
            let (next, won) = (AtomicUsize::new(0), AtomicUsize::new(0));
            let runs = data.prediction.runs;
            std::thread::scope(|s| {
                for _ in 0..threads.min(runs as usize) {
                    s.spawn(|| {
                        loop {
                            let k = next.fetch_add(1, Ordering::Relaxed) as u32;
                            if k >= runs {
                                break;
                            }
                            let cmds = [cmd.clone()];
                            let win = solution_run(&base, &cmds, &goal, rules.seed, k);
                            won.fetch_add(win as usize, Ordering::Relaxed);
                        }
                    });
                }
            });
            let w = won.into_inner();
            best = best.max(w);
            println!("({x:.0}, {y:.0}): wins {w} of {runs}");
            y += n[3];
        }
    }
    println!("most: {best}");
}
