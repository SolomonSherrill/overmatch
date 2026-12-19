//! How long a shot at a level's tank goes on, and what keeps it going: the shot recorded as the
//! game plays it, with what keeps the sim busy printed every second of sim time.
//! usage: long_cookoff [level] [shell] [x,y aim in the tank's drawing]... [cell_mm]
use overmatch_core::attack::{Aimed, Levels};
use overmatch_core::recording::{Batch, Recording, Run};
use overmatch_core::{EventKind, GameData, Resolution, SimParams, V2};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data = GameData::embedded();
    let levels = Levels::embedded(&data);
    let level = args.first().map_or("tiger_front", |s| s.as_str());
    let shell = args.get(1).map_or("heat_105", |s| s.as_str());
    let cell_mm: f32 = std::env::var("CELL")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(4.0);
    let level = levels
        .levels
        .iter()
        .find(|l| l.id == level)
        .expect("no such level");
    let res = Resolution { cell_mm };
    let points: Vec<V2> = args
        .iter()
        .skip(2)
        .map(|p| {
            let (x, y) = p.split_once(',').expect("x,y");
            V2::new(x.parse().unwrap(), y.parse().unwrap())
        })
        .collect();
    for at in points {
        let aimed = Aimed {
            shell: shell.into(),
            at,
            gun_height_m: level.gun_height_m,
        };
        let mut s = level.start(&data, res, 1).expect("level");
        let Some(cmd) = level.fire_command(&data, &SimParams::test_range(), res, &aimed) else {
            println!("{at:?}: misses");
            continue;
        };
        let events = s.sim.events.len();
        s.fire(&cmd);
        let mut rec = Recording::new(&s.sim);
        let mut run = Run::new(s, events);
        let mut seen = events;
        let mut next = 1.0;
        let t0 = run.session.sim.time;
        let mut screen = 0.0;
        while !run.done() {
            let mut b = Batch::default();
            run.advance(200, &mut b);
            rec.extend(b);
            if let Some(f) = rec.frames.last() {
                screen = f.screen_s;
            }
            let sim = &run.session.sim;
            for e in &sim.events[seen..] {
                let told = matches!(
                    e.kind,
                    EventKind::CookOff { .. }
                        | EventKind::Ignited { .. }
                        | EventKind::Explosion { .. }
                );
                if told && std::env::var("QUIET").is_err() {
                    println!("  {:8.3} s  {:?}", e.time - t0, e.kind);
                }
            }
            seen = sim.events.len();
            if sim.time - t0 >= next {
                let g = &sim.grid;
                let mut top = (0.0f32, 0u8);
                for k in 0..g.w * g.h {
                    if g.mat[k] != 0 && g.temp[k] > top.0 {
                        top = (g.temp[k], g.mat[k] as u8);
                    }
                }
                let hot = |t: f32| {
                    (0..g.w * g.h)
                        .filter(|&k| g.mat[k] != 0 && g.temp[k] > t)
                        .count()
                };
                println!(
                    "     hottest {:.0} K ({}), cells over 400 K: {}, over 330 K: {}",
                    top.0,
                    data.materials[top.1 as usize].id,
                    hot(400.0),
                    hot(330.0)
                );
                println!(
                    "  {:5.1} s sim, {:6.1} s shown: {:?}; {} pieces, {} particles",
                    sim.time - t0,
                    screen,
                    sim.busy_with(),
                    sim.bodies
                        .iter()
                        .filter(|b| b.alive && !b.exited && !b.asleep)
                        .count(),
                    sim.debris.iter().filter(|d| d.alive && !d.resting).count(),
                );
                next += 1.0;
            }
        }
        let sim = &run.session.sim;
        println!(
            "{at:?}: {:?}, ends after {:.2} s of sim time, {screen:.1} s shown; cooked off {}",
            sim.report.outcome,
            sim.time - t0,
            sim.cooked_off(0)
        );
    }
}
