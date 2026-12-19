//! What a shot into a soil berm costs per display frame, with the shell under way and while what it
//! threw up and undercut settles, at both cell sizes.
//! usage: berm [seconds]
use overmatch_core::probe::{Part, Probe};
use overmatch_core::recording::{Batch, Recording, Run};
use overmatch_core::session::Session;
use overmatch_core::{GameData, Resolution, SavedSetup, SimParams};
use std::time::Instant;

/// The shot as the game runs it: recorded, and shown at the speed it plays at. What has to fit in
/// the time of a display frame is what it costs to simulate that much of it.
fn play(session: Session, most_s: f64) {
    let mut rec = Recording::new(&session.sim);
    let mut run = Run::new(session, 0);
    // Milliseconds of work in each display frame, before and after the outcome is known.
    let mut frames: [Vec<f64>; 2] = Default::default();
    let mut shown = 0.0;
    let (mut spent, mut decided_at) = (0.0, f64::MAX);
    while !run.done() && run.session.sim.time < most_s {
        let mut batch = Batch::default();
        let start = Instant::now();
        run.advance(20, &mut batch);
        spent += start.elapsed().as_secs_f64() * 1e3;
        rec.extend(batch);
        let now = rec.frames.last().map_or(0.0, |f| f.screen_s * 120.0);
        if now <= shown {
            continue;
        }
        if run.session.sim.report.decided_at_s.is_some() {
            decided_at = decided_at.min(shown);
        }
        // (Spread evenly over the display frames it took.)
        let each = spent / (now - shown);
        while shown < now {
            let f = (shown.floor() + 1.0).min(now);
            let of = &mut frames[(shown >= decided_at) as usize];
            match of.last_mut() {
                Some(ms) if shown.fract() > 0.0 => *ms += each * (f - shown),
                _ => of.push(each * (f - shown)),
            }
            shown = f;
        }
        spent = 0.0;
    }
    for (what, f) in ["until decided", "after that"].iter().zip(&mut frames) {
        let n = f.len().max(1) as f64;
        let mean = f.iter().sum::<f64>() / n;
        let over = f.iter().filter(|ms| **ms > 6.5).count() as f64 / n;
        f.sort_by(f64::total_cmp);
        let q = |x: f64| f.get((f.len() as f64 * x) as usize).copied().unwrap_or(0.0);
        println!(
            "played, {what}: {} frames, mean {mean:.2} ms, median {:.2}, p95 {:.2}, max {:.2}, {:.0}% over 6.5",
            f.len(),
            q(0.5),
            q(0.95),
            q(1.0 - 1e-9),
            over * 100.0
        );
    }
}

struct Laps {
    last: Instant,
    s: [f64; Part::ALL.len()],
}

impl Probe for Laps {
    fn lap(&mut self, part: Part) {
        let now = Instant::now();
        self.s[part as usize] += (now - self.last).as_secs_f64();
        self.last = now;
    }
}

/// Where the time goes until the shot is decided, and in the second after.
fn split(mut session: Session) {
    let sim = &mut session.sim;
    let mut laps = Laps {
        last: Instant::now(),
        s: [0.0; Part::ALL.len()],
    };
    let mut after = None;
    while sim.time < after.unwrap_or(f64::MAX) && sim.time < 3.0 {
        laps.last = Instant::now();
        sim.step_probed(&mut laps);
        if after.is_none() && sim.report.decided_at_s.is_some() {
            println!(
                "  decided at {:.2} ms after {} steps:",
                sim.time * 1e3,
                sim.steps
            );
            for (p, s) in Part::ALL.iter().zip(&mut laps.s) {
                print!(" {p:?} {:.0} ms", *s * 1e3);
                *s = 0.0;
            }
            println!();
            after = Some(sim.time + 1.0);
        }
    }
    println!("  the second after, {} steps in all:", sim.steps);
    for (p, s) in Part::ALL.iter().zip(&laps.s) {
        print!(" {p:?} {:.0} ms", s * 1e3);
    }
    println!();
}

fn main() {
    let most_s: f64 = std::env::args()
        .nth(1)
        .map_or(4.0, |s| s.parse().expect("seconds"));
    let data = GameData::embedded();
    let text = include_str!("setups/berm.ron");
    for (name, cell_mm) in Resolution::PRESETS {
        let mut setup = SavedSetup::from_ron(text).expect("berm.ron");
        setup.range.resolution = Resolution { cell_mm };
        let session = setup.session(&data, SimParams::test_range()).expect("berm");
        println!("{name} ({cell_mm} mm):");
        let start = Instant::now();
        if std::env::var("SPLIT").is_ok() {
            split(session);
            continue;
        }
        play(session, most_s);
        println!("  {:.1} s of work in all", start.elapsed().as_secs_f64());
    }
}
