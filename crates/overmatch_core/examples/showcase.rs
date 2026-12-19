//! Looks for showcase shots (assets/data/showcase.ron): fires one shell at a level's tank at aim
//! points every few centimetres up its face, at Standard, and prints what each did.
//! usage: showcase <level id> <shell id> [step mm]

use overmatch_core::attack::{Aimed, Levels};
use overmatch_core::showcase::run_shot;
use overmatch_core::{GameData, V2};
use std::sync::Mutex;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(level), Some(shell)) = (args.first(), args.get(1)) else {
        eprintln!("usage: showcase <level id> <shell id> [step mm]");
        return;
    };
    let step: f64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(100.0);
    let data = GameData::embedded();
    let levels = Levels::embedded(&data);
    let level = levels
        .levels
        .iter()
        .find(|l| &l.id == level)
        .expect("no such level");
    let tank = data.tank(&level.tank).expect("its tank");
    let (lo, hi) = tank
        .section(level.facing)
        .bounds()
        .expect("a tank with cells");
    let x = (lo.x + hi.x) * 0.5;
    let ys: Vec<f64> = (0..)
        .map(|k| lo.y + step * (k as f64 + 0.5))
        .take_while(|y| *y < hi.y)
        .collect();
    let out = Mutex::new(Vec::new());
    let threads =
        std::thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(3).max(1));
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(&y) = ys.get(k) else { break };
                    let shot = Aimed {
                        shell: shell.clone(),
                        at: V2::new(x, y),
                        gun_height_m: level.gun_height_m,
                    };
                    let seen = run_shot(&data, &levels, level, &shot);
                    out.lock().unwrap().push((y, seen));
                }
            });
        }
    });
    let mut all = out.into_inner().unwrap();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (y, seen) in all {
        match seen {
            Some(s) => println!(
                "at ({x:.0}, {y:.0}): {:?}, cook-off {}, crew down {}/{}, gun {} engine {}",
                s.outcome,
                s.progress.cook_off,
                s.progress.crew_down,
                s.progress.crew,
                s.progress.gun_out,
                s.progress.engine_out
            ),
            None => println!("at ({x:.0}, {y:.0}): could not be run"),
        }
    }
}
